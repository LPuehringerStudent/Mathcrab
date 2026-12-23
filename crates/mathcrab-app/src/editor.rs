//! Toolkit-free linear text editing primitives for math regions.
//!
//! This module owns the active source buffer, caret/selection state,
//! grapheme-safe cursor movement, plain-text clipboard helpers and the
//! built-in math templates. It contains no egui types and is fully unit-tested
//! without a windowing system.

use std::ops::Range;

/// A byte range of source text. Offsets always lie on UTF-8 scalar boundaries.
pub type ByteRange = Range<usize>;

/// Caret and selection anchor in byte offsets into a source buffer.
///
/// `focus` is the caret; `anchor` is the fixed end of a selection. A collapsed
/// selection has `anchor == focus`. Invariant: both offsets are clamped to
/// the buffer and snapped to grapheme boundaries before use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    /// Fixed end of the selection.
    pub anchor: usize,
    /// Moving caret end of the selection.
    pub focus: usize,
}

impl Selection {
    /// Create a collapsed caret selection at `offset`.
    pub const fn caret(offset: usize) -> Self {
        Self {
            anchor: offset,
            focus: offset,
        }
    }

    /// Create a selection between `anchor` and `focus`.
    pub const fn range(anchor: usize, focus: usize) -> Self {
        Self { anchor, focus }
    }

    /// Lower byte offset of the selection.
    pub fn start(&self) -> usize {
        self.anchor.min(self.focus)
    }

    /// Upper byte offset of the selection.
    pub fn end(&self) -> usize {
        self.anchor.max(self.focus)
    }

    /// True when there is no selected text.
    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus
    }

    /// Caret byte offset (`focus`).
    pub fn caret_offset(&self) -> usize {
        self.focus
    }

    /// Normalized half-open byte range.
    pub fn byte_range(&self) -> ByteRange {
        self.start()..self.end()
    }

    /// Clamp both ends to `text` and snap them to grapheme boundaries.
    pub fn clamped(self, text: &str) -> Self {
        Self {
            anchor: snap_grapheme_boundary(text, self.anchor),
            focus: snap_grapheme_boundary(text, self.focus),
        }
    }
}

fn is_regional_indicator(c: char) -> bool {
    matches!(c, '\u{1F1E6}'..='\u{1F1FF}')
}

fn is_variation_selector(c: char) -> bool {
    matches!(c, '\u{FE0E}' | '\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

fn is_emoji_modifier(c: char) -> bool {
    matches!(c, '\u{1F3FB}'..='\u{1F3FF}')
}

fn is_extend(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036F}'
            | '\u{0483}'..='\u{0489}'
            | '\u{0591}'..='\u{05BD}'
            | '\u{05BF}'
            | '\u{05C1}'..='\u{05C2}'
            | '\u{0610}'..='\u{061A}'
            | '\u{064B}'..='\u{065F}'
            | '\u{0670}'
            | '\u{06D6}'..='\u{06DC}'
            | '\u{06DF}'..='\u{06E4}'
            | '\u{06E7}'..='\u{06E8}'
            | '\u{06EA}'..='\u{06ED}'
            | '\u{0900}'..='\u{0903}'
            | '\u{093A}'..='\u{093C}'
            | '\u{0941}'..='\u{0948}'
            | '\u{094D}'
            | '\u{0951}'..='\u{0957}'
            | '\u{0962}'..='\u{0963}'
            | '\u{0981}'
            | '\u{09BC}'
            | '\u{09BE}'..='\u{09C4}'
            | '\u{09C7}'..='\u{09C8}'
            | '\u{09CB}'..='\u{09CD}'
            | '\u{09D7}'
            | '\u{09E2}'..='\u{09E3}'
            | '\u{0A01}'..='\u{0A02}'
            | '\u{0A3C}'
            | '\u{0A3E}'..='\u{0A42}'
            | '\u{0A47}'..='\u{0A48}'
            | '\u{0A4B}'..='\u{0A4D}'
            | '\u{0A51}'
            | '\u{0A70}'..='\u{0A71}'
            | '\u{0A75}'
            | '\u{0ABC}'
            | '\u{0ABE}'..='\u{0AC5}'
            | '\u{0AC7}'..='\u{0AC9}'
            | '\u{0ACB}'..='\u{0ACD}'
            | '\u{0AE2}'..='\u{0AE3}'
            | '\u{0B01}'
            | '\u{0B3C}'
            | '\u{0B3E}'..='\u{0B44}'
            | '\u{0B47}'..='\u{0B48}'
            | '\u{0B4B}'..='\u{0B4D}'
            | '\u{0B55}'..='\u{0B57}'
            | '\u{0B62}'..='\u{0B63}'
            | '\u{0BBE}'..='\u{0BC2}'
            | '\u{0BC6}'..='\u{0BC8}'
            | '\u{0BCA}'..='\u{0BCD}'
            | '\u{0BD7}'
            | '\u{0C00}'..='\u{0C04}'
            | '\u{0C3E}'..='\u{0C44}'
            | '\u{0C46}'..='\u{0C48}'
            | '\u{0C4A}'..='\u{0C4D}'
            | '\u{0C55}'..='\u{0C56}'
            | '\u{0C62}'..='\u{0C63}'
            | '\u{0C81}'
            | '\u{0CBC}'
            | '\u{0CBE}'..='\u{0CC4}'
            | '\u{0CC6}'..='\u{0CC8}'
            | '\u{0CCA}'..='\u{0CCD}'
            | '\u{0CD5}'..='\u{0CD6}'
            | '\u{0CE2}'..='\u{0CE3}'
            | '\u{0D00}'..='\u{0D01}'
            | '\u{0D3B}'..='\u{0D3C}'
            | '\u{0D3E}'..='\u{0D44}'
            | '\u{0D46}'..='\u{0D48}'
            | '\u{0D4A}'..='\u{0D4D}'
            | '\u{0D57}'
            | '\u{0D62}'..='\u{0D63}'
            | '\u{0D81}'..='\u{0D82}'
            | '\u{0DCA}'
            | '\u{0DCF}'..='\u{0DD4}'
            | '\u{0DD6}'
            | '\u{0DD8}'..='\u{0DDF}'
            | '\u{0DF2}'..='\u{0DF3}'
            | '\u{0E31}'
            | '\u{0E34}'..='\u{0E3A}'
            | '\u{0E47}'..='\u{0E4E}'
            | '\u{0EB1}'
            | '\u{0EB4}'..='\u{0EBC}'
            | '\u{0EC8}'..='\u{0ECD}'
            | '\u{0F18}'..='\u{0F19}'
            | '\u{0F35}'
            | '\u{0F37}'
            | '\u{0F39}'
            | '\u{0F71}'..='\u{0F7E}'
            | '\u{0F80}'..='\u{0F84}'
            | '\u{0F86}'..='\u{0F87}'
            | '\u{0F8D}'..='\u{0F97}'
            | '\u{0F99}'..='\u{0FBC}'
            | '\u{102D}'..='\u{1030}'
            | '\u{1032}'..='\u{1037}'
            | '\u{1039}'..='\u{103A}'
            | '\u{103D}'..='\u{103E}'
            | '\u{1058}'..='\u{1059}'
            | '\u{105E}'..='\u{1060}'
            | '\u{1071}'..='\u{1074}'
            | '\u{1082}'
            | '\u{1085}'..='\u{1086}'
            | '\u{108D}'
            | '\u{109D}'
            | '\u{135D}'..='\u{135F}'
            | '\u{1712}'..='\u{1715}'
            | '\u{1732}'..='\u{1734}'
            | '\u{1752}'..='\u{1753}'
            | '\u{1772}'..='\u{1773}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{17B7}'..='\u{17BD}'
            | '\u{17C6}'
            | '\u{17C9}'..='\u{17D3}'
            | '\u{17DD}'
            | '\u{180B}'..='\u{180D}'
            | '\u{1885}'..='\u{1886}'
            | '\u{18A9}'
            | '\u{1920}'..='\u{1922}'
            | '\u{1927}'..='\u{1928}'
            | '\u{1932}'
            | '\u{1939}'..='\u{193B}'
            | '\u{1A17}'..='\u{1A18}'
            | '\u{1A1B}'
            | '\u{1A56}'
            | '\u{1A58}'..='\u{1A5E}'
            | '\u{1A60}'
            | '\u{1A62}'
            | '\u{1A65}'..='\u{1A6C}'
            | '\u{1A73}'..='\u{1A7C}'
            | '\u{1A7F}'
            | '\u{1AB0}'..='\u{1ACE}'
            | '\u{1B00}'..='\u{1B03}'
            | '\u{1B34}'
            | '\u{1B36}'..='\u{1B3A}'
            | '\u{1B3C}'
            | '\u{1B42}'
            | '\u{1B6B}'..='\u{1B73}'
            | '\u{1B80}'..='\u{1B81}'
            | '\u{1BA2}'..='\u{1BA5}'
            | '\u{1BA8}'..='\u{1BA9}'
            | '\u{1BAB}'..='\u{1BAD}'
            | '\u{1BE6}'
            | '\u{1BE8}'..='\u{1BE9}'
            | '\u{1BED}'
            | '\u{1BEF}'..='\u{1BF1}'
            | '\u{1C2C}'..='\u{1C33}'
            | '\u{1C36}'..='\u{1C37}'
            | '\u{1CD0}'..='\u{1CD2}'
            | '\u{1CD4}'..='\u{1CE0}'
            | '\u{1CE2}'..='\u{1CE8}'
            | '\u{1CED}'
            | '\u{1CF4}'
            | '\u{1CF8}'..='\u{1CF9}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20F0}'
            | '\u{2CEF}'..='\u{2CF1}'
            | '\u{2D7F}'
            | '\u{2DE0}'..='\u{2DFF}'
            | '\u{302A}'..='\u{302F}'
            | '\u{3099}'..='\u{309A}'
            | '\u{A66F}'
            | '\u{A674}'..='\u{A67D}'
            | '\u{A69E}'..='\u{A69F}'
            | '\u{A6F0}'..='\u{A6F1}'
            | '\u{A802}'
            | '\u{A806}'
            | '\u{A80B}'
            | '\u{A825}'..='\u{A826}'
            | '\u{A8C4}'..='\u{A8C5}'
            | '\u{A8E0}'..='\u{A8F1}'
            | '\u{A8FF}'
            | '\u{A926}'..='\u{A92D}'
            | '\u{A947}'..='\u{A951}'
            | '\u{A980}'..='\u{A982}'
            | '\u{A9B3}'
            | '\u{A9B6}'..='\u{A9B9}'
            | '\u{A9BC}'
            | '\u{A9E5}'
            | '\u{AA29}'..='\u{AA2E}'
            | '\u{AA31}'..='\u{AA32}'
            | '\u{AA35}'..='\u{AA36}'
            | '\u{AA43}'
            | '\u{AA4C}'
            | '\u{AA7C}'
            | '\u{AAB0}'
            | '\u{AAB2}'..='\u{AAB4}'
            | '\u{AAB7}'..='\u{AAB8}'
            | '\u{AABE}'..='\u{AABF}'
            | '\u{AAC1}'
            | '\u{AAEC}'..='\u{AAED}'
            | '\u{AAF6}'
            | '\u{ABE5}'
            | '\u{ABE8}'
            | '\u{ABED}'
            | '\u{FB1E}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FE20}'..='\u{FE2F}'
            | '\u{1F3FB}'..='\u{1F3FF}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

fn is_hangul_l(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{115F}' | '\u{A960}'..='\u{A97C}')
}

fn is_hangul_v(c: char) -> bool {
    matches!(c, '\u{1160}'..='\u{11A7}' | '\u{D7B0}'..='\u{D7C6}')
}

fn is_hangul_t(c: char) -> bool {
    matches!(c, '\u{11A8}'..='\u{11FF}' | '\u{D7CB}'..='\u{D7FB}')
}

fn is_hangul_syllable(c: char) -> bool {
    matches!(c, '\u{AC00}'..='\u{D7A3}')
}

/// Return the byte offsets of every grapheme cluster boundary in `text`.
///
/// This is a compact subset of UAX #29 sufficient for editable source text:
/// CRLF, combining marks and variation selectors, emoji modifiers, ZWJ
/// sequences, regional indicator pairs and Hangul jamo/syllable clusters.
pub fn grapheme_boundaries(text: &str) -> Vec<usize> {
    if text.bytes().all(|byte| byte.is_ascii() && byte != b'\r') {
        return (0..=text.len()).collect();
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut boundaries = Vec::with_capacity(chars.len() + 1);
    boundaries.push(0);
    let mut i = 0usize;
    while i < chars.len() {
        let (_, first) = chars[i];
        i += 1;
        if first == '\r' && i < chars.len() && chars[i].1 == '\n' {
            i += 1;
        } else if is_regional_indicator(first) {
            if i < chars.len() && is_regional_indicator(chars[i].1) {
                i += 1;
            }
            while i < chars.len() && (is_extend(chars[i].1) || is_variation_selector(chars[i].1)) {
                i += 1;
            }
        } else if is_hangul_l(first)
            || is_hangul_v(first)
            || is_hangul_t(first)
            || is_hangul_syllable(first)
        {
            let mut state = if is_hangul_l(first) {
                HangulState::L
            } else if is_hangul_v(first) {
                HangulState::V
            } else if is_hangul_t(first) {
                HangulState::T
            } else {
                // AC00..D7A3: LV when (code - AC00) % 28 == 0, otherwise LVT.
                let offset = first as u32 - 0xAC00;
                if offset.is_multiple_of(28) {
                    HangulState::Lv
                } else {
                    HangulState::Lvt
                }
            };
            while i < chars.len() {
                let (_, next) = chars[i];
                let Some(next_state) = state.advance(next) else {
                    break;
                };
                state = next_state;
                i += 1;
            }
            while i < chars.len() && (is_extend(chars[i].1) || is_variation_selector(chars[i].1)) {
                i += 1;
            }
        } else {
            while i < chars.len() {
                let next = chars[i].1;
                if next == '\u{200D}' {
                    i += 1;
                    if i < chars.len() {
                        i += 1;
                    }
                    continue;
                }
                if is_extend(next) || is_variation_selector(next) || is_emoji_modifier(next) {
                    i += 1;
                    continue;
                }
                break;
            }
        }
        boundaries.push(chars.get(i).map_or(text.len(), |(byte, _)| *byte));
    }
    boundaries
}

#[derive(Debug, Clone, Copy)]
enum HangulState {
    L,
    V,
    T,
    Lv,
    Lvt,
}

impl HangulState {
    fn advance(self, next: char) -> Option<Self> {
        use HangulState::{L, Lv, Lvt, T, V};
        match (self, next) {
            (L, c) if is_hangul_l(c) => Some(L),
            (L, c) if is_hangul_v(c) => Some(V),
            (L, c) if is_hangul_syllable(c) => Some(if (c as u32 - 0xAC00).is_multiple_of(28) {
                Lv
            } else {
                Lvt
            }),
            (V, c) if is_hangul_v(c) => Some(V),
            (V, c) if is_hangul_t(c) => Some(T),
            (Lv, c) if is_hangul_v(c) => Some(V),
            (Lv, c) if is_hangul_t(c) => Some(T),
            (Lvt, c) if is_hangul_t(c) => Some(T),
            (T, c) if is_hangul_t(c) => Some(T),
            _ => None,
        }
    }
}

/// Snap `byte` to the nearest grapheme boundary in `text`.
///
/// Offsets outside the string clamp to the start or end. Ties choose the
/// lower boundary so caret movement never jumps forward unexpectedly.
pub fn snap_grapheme_boundary(text: &str, byte: usize) -> usize {
    if byte == 0 || text.is_empty() {
        return 0;
    }
    if byte >= text.len() {
        return text.len();
    }
    let boundaries = grapheme_boundaries(text);
    let mut previous = 0usize;
    for &boundary in &boundaries {
        if boundary == byte {
            return boundary;
        }
        if boundary > byte {
            return if byte - previous <= boundary - byte {
                previous
            } else {
                boundary
            };
        }
        previous = boundary;
    }
    text.len()
}

/// Next grapheme boundary strictly after `byte`, clamped to the string length.
pub fn next_grapheme_boundary(text: &str, byte: usize) -> usize {
    if byte >= text.len() {
        return text.len();
    }
    let snapped = snap_grapheme_boundary(text, byte);
    grapheme_boundaries(text)
        .into_iter()
        .find(|&boundary| boundary > snapped)
        .unwrap_or(text.len())
}

/// Previous grapheme boundary strictly before `byte`, clamped to zero.
pub fn prev_grapheme_boundary(text: &str, byte: usize) -> usize {
    if byte == 0 {
        return 0;
    }
    let snapped = snap_grapheme_boundary(text, byte.min(text.len()));
    if snapped == 0 {
        return 0;
    }
    grapheme_boundaries(text)
        .into_iter()
        .rev()
        .find(|&boundary| boundary < snapped)
        .unwrap_or(0)
}

/// Mutable linear source buffer with a caret/selection selection.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditBuffer {
    text: String,
    selection: Selection,
}

impl EditBuffer {
    /// Create an empty buffer with the caret at offset zero.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a buffer from source text with the caret at the end.
    pub fn from_source(source: impl Into<String>) -> Self {
        let text = source.into();
        let selection = Selection::caret(text.len()).clamped(&text);
        Self { text, selection }
    }

    /// Create a buffer with an initial selection (clamped defensively).
    pub fn with_selection(source: impl Into<String>, selection: Selection) -> Self {
        let text = source.into();
        let selection = selection.clamped(&text);
        Self { text, selection }
    }

    /// Current linear source text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Current selection and caret.
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Caret byte offset (`selection.focus`).
    pub fn caret(&self) -> usize {
        self.selection.focus
    }

    /// Selected source text, or `None` when the selection is empty.
    pub fn selected_text(&self) -> Option<&str> {
        if self.selection.is_empty() {
            None
        } else {
            self.text.get(self.selection.byte_range())
        }
    }

    /// Replace both text and selection (used by undo/redo restoration).
    pub fn restore(&mut self, source: &str, selection: Selection) -> bool {
        let before_text = self.text.clone();
        let before_selection = self.selection;
        self.text.clear();
        self.text.push_str(source);
        self.selection = selection.clamped(&self.text);
        self.text != before_text || self.selection != before_selection
    }

    /// Move the caret to `byte`, snapping to a grapheme boundary.
    pub fn set_caret(&mut self, byte: usize) -> bool {
        self.set_selection(byte, byte)
    }

    /// Set anchor and focus, snapping both to grapheme boundaries.
    pub fn set_selection(&mut self, anchor: usize, focus: usize) -> bool {
        let next = Selection { anchor, focus }.clamped(&self.text);
        let changed = next != self.selection;
        self.selection = next;
        changed
    }

    /// Select the entire source.
    pub fn select_all(&mut self) -> bool {
        let changed = self.selection != Selection::range(0, self.text.len());
        self.selection = Selection::range(0, self.text.len());
        changed
    }

    /// Select a word around `byte`, or the single grapheme under the caret.
    ///
    /// Word characters are Unicode alphanumerics and `_`; clicking a
    /// non-word character selects that grapheme cluster.
    pub fn select_word_at(&mut self, byte: usize) -> bool {
        if self.text.is_empty() {
            return false;
        }
        let clamped = byte.min(self.text.len());
        let mut chosen_index = snap_grapheme_boundary(&self.text, clamped);
        if chosen_index == self.text.len()
            && let Some((previous_start, _)) = self.text.char_indices().next_back()
        {
            chosen_index = previous_start;
        }
        let Some((_, chosen_char)) = self.text[chosen_index..].char_indices().next() else {
            return false;
        };
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        if !is_word(chosen_char) {
            let start = snap_grapheme_boundary(&self.text, chosen_index);
            let end = next_grapheme_boundary(&self.text, start);
            return self.set_selection(start, end);
        }
        let mut start = chosen_index;
        while start > 0 {
            let Some((index, c)) = self.text[..start].char_indices().next_back() else {
                break;
            };
            if is_word(c) {
                start = index;
            } else {
                break;
            }
        }
        let mut end = chosen_index + chosen_char.len_utf8();
        while end < self.text.len() {
            let Some((offset, c)) = self.text[end..].char_indices().next() else {
                break;
            };
            if offset != 0 {
                break;
            }
            if is_word(c) {
                end += c.len_utf8();
            } else {
                break;
            }
        }
        self.set_selection(start, end)
    }

    /// Replace the current selection with `text`, or insert at the caret.
    ///
    /// Returns `true` when the buffer text changed. The caret ends after the
    /// inserted text.
    pub fn replace_selection(&mut self, text: &str) -> bool {
        let range = self.selection.byte_range();
        self.replace_range(range, text)
    }

    /// Insert one character, replacing the selection if any.
    pub fn insert_char(&mut self, c: char) -> bool {
        let mut encoded = [0u8; 4];
        self.replace_selection(c.encode_utf8(&mut encoded))
    }

    /// Insert plain text at the caret or replace the selection.
    pub fn insert_text(&mut self, text: &str) -> bool {
        self.replace_selection(text)
    }

    /// Insert a line break at the caret or replace the selection.
    pub fn insert_newline(&mut self) -> bool {
        self.replace_selection("\n")
    }

    /// Replace a byte range (clamped and snapped to grapheme boundaries).
    pub fn replace_range(&mut self, range: ByteRange, replacement: &str) -> bool {
        let start = snap_grapheme_boundary(&self.text, range.start);
        let end = snap_grapheme_boundary(&self.text, range.end.max(range.start));
        let range = start..end;
        let before_text = self.text.clone();
        let before_selection = self.selection;
        if range.is_empty() && replacement.is_empty() {
            return false;
        }
        let mut next = String::with_capacity(self.text.len() - range.len() + replacement.len());
        next.push_str(&self.text[..range.start]);
        next.push_str(replacement);
        next.push_str(&self.text[range.end..]);
        self.text = next;
        let caret = range.start + replacement.len();
        self.selection = Selection::caret(caret).clamped(&self.text);
        self.text != before_text || self.selection != before_selection
    }

    /// Delete the selection, or one grapheme before the caret.
    pub fn delete_backward(&mut self) -> bool {
        if !self.selection.is_empty() {
            return self.delete_selection();
        }
        if self.selection.focus == 0 {
            return false;
        }
        let end = self.selection.focus;
        let start = prev_grapheme_boundary(&self.text, end);
        if start == end {
            return false;
        }
        self.replace_range(start..end, "")
    }

    /// Delete the selection, or one grapheme after the caret.
    pub fn delete_forward(&mut self) -> bool {
        if !self.selection.is_empty() {
            return self.delete_selection();
        }
        let start = self.selection.focus;
        let end = next_grapheme_boundary(&self.text, start);
        if start == end {
            return false;
        }
        self.replace_range(start..end, "")
    }

    /// Delete the selected range without changing the clipboard.
    pub fn delete_selection(&mut self) -> bool {
        if self.selection.is_empty() {
            return false;
        }
        let range = self.selection.byte_range();
        self.replace_range(range, "")
    }

    /// Return the selected text (if any) for a plain-text copy.
    pub fn copy_selection(&self) -> Option<String> {
        self.selected_text().map(str::to_string)
    }

    /// Copy the selected text and delete it from the buffer.
    pub fn cut_selection(&mut self) -> Option<String> {
        let copied = self.copy_selection()?;
        self.delete_selection();
        Some(copied)
    }

    /// Replace the selection (or insert at the caret) with clipboard text.
    pub fn paste(&mut self, text: &str) -> bool {
        self.replace_selection(text)
    }

    /// Move the caret left by one grapheme, optionally extending selection.
    pub fn move_left(&mut self, extend: bool) -> bool {
        if !extend && !self.selection.is_empty() {
            return self.set_caret(self.selection.start());
        }
        let target = prev_grapheme_boundary(&self.text, self.selection.focus);
        self.move_focus_to(target, extend)
    }

    /// Move the caret right by one grapheme, optionally extending selection.
    pub fn move_right(&mut self, extend: bool) -> bool {
        if !extend && !self.selection.is_empty() {
            return self.set_caret(self.selection.end());
        }
        let target = next_grapheme_boundary(&self.text, self.selection.focus);
        self.move_focus_to(target, extend)
    }

    /// Move to the start of the current line (or selection start).
    pub fn move_home(&mut self, extend: bool) -> bool {
        if !extend && !self.selection.is_empty() {
            return self.set_caret(self.selection.start());
        }
        let target = line_start(&self.text, self.selection.focus);
        self.move_focus_to(target, extend)
    }

    /// Move to the end of the current line (or selection end).
    pub fn move_end(&mut self, extend: bool) -> bool {
        if !extend && !self.selection.is_empty() {
            return self.set_caret(self.selection.end());
        }
        let target = line_end(&self.text, self.selection.focus);
        self.move_focus_to(target, extend)
    }

    /// Move to the start of the whole source.
    pub fn move_document_start(&mut self, extend: bool) -> bool {
        self.move_focus_to(0, extend)
    }

    /// Move to the end of the whole source.
    pub fn move_document_end(&mut self, extend: bool) -> bool {
        self.move_focus_to(self.text.len(), extend)
    }

    /// Move up one line preserving grapheme column, optionally extending.
    pub fn move_up(&mut self, extend: bool) -> bool {
        if !extend && !self.selection.is_empty() {
            return self.set_caret(self.selection.start());
        }
        let focus = self.selection.focus;
        let start = line_start(&self.text, focus);
        if start == 0 {
            return self.move_focus_to(0, extend);
        }
        let previous_end = start - 1;
        let previous_start = line_start(&self.text, previous_end);
        let column = self.text[start..focus].chars().count();
        let target = offset_for_column(&self.text, previous_start, previous_end, column);
        self.move_focus_to(target, extend)
    }

    /// Move down one line preserving grapheme column, optionally extending.
    pub fn move_down(&mut self, extend: bool) -> bool {
        if !extend && !self.selection.is_empty() {
            return self.set_caret(self.selection.end());
        }
        let focus = self.selection.focus;
        let start = line_start(&self.text, focus);
        let end = line_end(&self.text, focus);
        if end >= self.text.len() {
            return self.move_focus_to(self.text.len(), extend);
        }
        let next_start = end + 1;
        let next_end = line_end(&self.text, next_start);
        let column = self.text[start..focus].chars().count();
        let target = offset_for_column(&self.text, next_start, next_end, column);
        self.move_focus_to(target, extend)
    }

    /// Insert a math template around the selection or at the caret.
    ///
    /// The selection (if any) fills the first placeholder; otherwise the
    /// caret is placed inside the first empty placeholder.
    pub fn insert_template(&mut self, template: Template) -> bool {
        let selected = self.selected_text().unwrap_or("").to_string();
        let start = self.selection.start();
        let (replacement, placeholder_from_start) = match template {
            Template::Fraction => {
                if selected.is_empty() {
                    ("()/()".to_string(), 1usize)
                } else {
                    let text = format!("({selected})/()");
                    let caret = text.len() - 1;
                    (text, caret)
                }
            }
            Template::Power => {
                if selected.is_empty() {
                    ("()^()".to_string(), 1usize)
                } else {
                    let text = format!("({selected})^()");
                    let caret = text.len() - 1;
                    (text, caret)
                }
            }
            Template::Sqrt => {
                if selected.is_empty() {
                    ("sqrt()".to_string(), 5usize)
                } else {
                    let text = format!("sqrt({selected})");
                    let caret = text.len();
                    (text, caret)
                }
            }
            Template::Parentheses => {
                if selected.is_empty() {
                    ("()".to_string(), 1usize)
                } else {
                    let text = format!("({selected})");
                    let caret = text.len();
                    (text, caret)
                }
            }
        };
        let range = self.selection.byte_range();
        let replacement_len = replacement.len();
        let mut next = String::with_capacity(self.text.len() - range.len() + replacement_len);
        next.push_str(&self.text[..range.start]);
        next.push_str(&replacement);
        next.push_str(&self.text[range.end..]);
        let before = std::mem::replace(&mut self.text, next);
        let caret = start + placeholder_from_start.min(replacement_len);
        self.selection = Selection::caret(caret).clamped(&self.text);
        self.text != before
    }

    /// Delete characters around the caret as requested by an IME update.
    ///
    /// `before_chars` and `after_chars` are scalar counts and are naturally
    /// bounded by the buffer length; oversized requests simply stop at the
    /// start/end of the source.
    pub fn delete_ime_surrounding(&mut self, before_chars: usize, after_chars: usize) -> bool {
        if self.selection.is_empty() && before_chars == 0 && after_chars == 0 {
            return false;
        }
        if !self.selection.is_empty() {
            return self.delete_selection();
        }
        let caret = self.selection.focus;
        let mut start = caret;
        let mut remaining = before_chars;
        while remaining > 0 && start > 0 {
            start = prev_grapheme_boundary(&self.text, start);
            remaining -= 1;
        }
        let mut end = caret;
        let mut remaining = after_chars;
        while remaining > 0 && end < self.text.len() {
            end = next_grapheme_boundary(&self.text, end);
            remaining -= 1;
        }
        if start == end {
            return false;
        }
        self.replace_range(start..end, "")
    }

    fn move_focus_to(&mut self, target: usize, extend: bool) -> bool {
        let focus = snap_grapheme_boundary(&self.text, target);
        let anchor = if extend { self.selection.anchor } else { focus };
        let next = Selection { anchor, focus }.clamped(&self.text);
        let changed = next != self.selection;
        self.selection = next;
        changed
    }
}

fn line_start(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text[..offset].rfind('\n').map_or(0, |index| index + 1)
}

fn line_end(text: &str, offset: usize) -> usize {
    let offset = offset.min(text.len());
    text[offset..]
        .find('\n')
        .map_or(text.len(), |index| offset + index)
}

fn offset_for_column(text: &str, line_start: usize, line_end: usize, column: usize) -> usize {
    let line = &text[line_start..line_end];
    for (count, (byte, _)) in line.char_indices().enumerate() {
        if count == column {
            return line_start + byte;
        }
    }
    line_start + line.len()
}

/// Built-in linear math templates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Template {
    /// Fraction template: `()/()` or `(selected)/()`.
    Fraction,
    /// Power template: `()^()` or `(selected)^()`.
    Power,
    /// Square-root template: `sqrt()` or `sqrt(selected)`.
    Sqrt,
    /// Parentheses template: `()` or `(selected)`.
    Parentheses,
}

impl Template {
    /// All templates in toolbar order.
    pub const ALL: [Self; 4] = [Self::Fraction, Self::Power, Self::Sqrt, Self::Parentheses];

    /// Short human-readable label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Fraction => "Fraction",
            Self::Power => "Power",
            Self::Sqrt => "Sqrt",
            Self::Parentheses => "Parentheses",
        }
    }

    /// Keyboard shortcut suffix (`Alt+1`..`Alt+4`).
    pub fn shortcut_number(self) -> u8 {
        match self {
            Self::Fraction => 1,
            Self::Power => 2,
            Self::Sqrt => 3,
            Self::Parentheses => 4,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grapheme_boundaries_handle_unicode_clusters() {
        let family = "a👨‍👩‍👧‍👦b";
        let boundaries = grapheme_boundaries(family);
        assert_eq!(boundaries, vec![0, 1, 26, 27]);
        assert_eq!(next_grapheme_boundary(family, 1), 26);
        assert_eq!(prev_grapheme_boundary(family, 26), 1);

        let flag = "🇦🇹x";
        assert_eq!(grapheme_boundaries(flag), vec![0, 8, 9]);

        let combining = "e\u{0301}x";
        assert_eq!(grapheme_boundaries(combining), vec![0, 3, 4]);

        let crlf = "a\r\nb";
        assert_eq!(grapheme_boundaries(crlf), vec![0, 1, 3, 4]);

        let hangul = "한글";
        assert_eq!(grapheme_boundaries(hangul), vec![0, 3, 6]);
    }

    #[test]
    fn caret_operations_never_split_utf8_or_graphemes() {
        let mut buffer = EditBuffer::from_source("αβ🙂e\u{0301}");
        assert_eq!(buffer.caret(), buffer.text().len());
        assert!(buffer.move_left(false));
        // Prev boundary skips the combining mark as part of 'é'.
        assert_eq!(buffer.caret(), "αβ🙂".len());
        assert!(buffer.move_left(false));
        assert_eq!(buffer.caret(), "αβ".len());
        assert!(buffer.delete_forward());
        assert_eq!(buffer.text(), "αβe\u{0301}");
        assert!(buffer.move_home(false));
        assert_eq!(buffer.caret(), 0);
        assert!(buffer.delete_forward());
        assert_eq!(buffer.text(), "βe\u{0301}");
        assert_eq!(buffer.caret(), 0);

        // Inserting multi-byte text clamps and keeps boundaries aligned.
        assert!(buffer.set_caret("β".len()));
        assert!(buffer.insert_text("🦀"));
        assert_eq!(buffer.text(), "β🦀e\u{0301}");
        assert_eq!(buffer.caret(), "β🦀".len());
        assert!(buffer.move_left(false));
        assert_eq!(buffer.caret(), "β".len());
        assert!(buffer.delete_backward());
        assert_eq!(buffer.text(), "🦀e\u{0301}");
    }

    #[test]
    fn selection_replacement_and_clipboard_round_trip() {
        let mut buffer = EditBuffer::from_source("F := (1/2)");
        assert!(buffer.select_all());
        assert_eq!(buffer.selected_text(), Some("F := (1/2)"));
        assert_eq!(buffer.copy_selection().as_deref(), Some("F := (1/2)"));
        assert!(buffer.insert_text("x"));
        assert_eq!(buffer.text(), "x");
        assert_eq!(buffer.caret(), 1);

        assert!(buffer.set_selection(0, 1));
        assert_eq!(buffer.cut_selection().as_deref(), Some("x"));
        assert_eq!(buffer.text(), "");
        assert_eq!(buffer.copy_selection(), None);
        assert!(buffer.paste("2 + 2"));
        assert_eq!(buffer.text(), "2 + 2");
        assert_eq!(buffer.caret(), 5);
        assert!(!buffer.paste("")); // inserting empty at collapsed caret is a no-op
        assert_eq!(buffer.text(), "2 + 2");

        // Replacing a selection with pasted UTF-8 text.
        assert!(buffer.set_selection(0, 5));
        assert!(buffer.paste("(α + β)"));
        assert_eq!(buffer.text(), "(α + β)");
        assert_eq!(buffer.caret(), buffer.text().len());
    }

    #[test]
    fn word_selection_and_home_end_navigation() {
        let mut buffer = EditBuffer::from_source("alpha + beta_2\nsecond line");
        assert!(buffer.select_word_at(1));
        assert_eq!(buffer.selected_text(), Some("alpha"));
        assert!(buffer.select_word_at(9));
        assert_eq!(buffer.selected_text(), Some("beta_2"));

        // Mid-scalar offsets are snapped safely instead of panicking.
        let mut unicode = EditBuffer::from_source("αβ γ");
        assert!(unicode.select_word_at(1));
        assert_eq!(unicode.selected_text(), Some("αβ"));
        assert!(unicode.select_word_at(6));
        assert_eq!(unicode.selected_text(), Some("γ"));

        let mut line = EditBuffer::from_source("abc\ndefgh\nij");
        assert!(line.set_caret(5));
        assert!(line.move_home(false));
        assert_eq!(line.caret(), 4);
        assert!(line.move_end(false));
        assert_eq!(line.caret(), 9);
        assert!(line.move_document_start(false));
        assert_eq!(line.caret(), 0);
        assert!(line.move_document_end(false));
        assert_eq!(line.caret(), line.text().len());
        assert!(line.set_caret(7));
        assert!(line.move_up(false));
        // Column 3 on "defgh" line maps to column 3 on "abc".
        assert_eq!(line.caret(), 3);
        assert!(line.move_down(false));
        assert_eq!(line.caret(), 7);
    }

    #[test]
    fn shift_movement_preserves_anchor_and_collapse_rules() {
        let mut buffer = EditBuffer::from_source("12+34");
        assert!(buffer.set_caret(2));
        assert!(buffer.move_right(true));
        assert_eq!(buffer.selection(), Selection::range(2, 3));
        assert_eq!(buffer.selected_text(), Some("+"));
        assert!(buffer.move_right(true));
        assert_eq!(buffer.selection(), Selection::range(2, 4));
        assert!(buffer.move_left(false));
        assert_eq!(buffer.selection(), Selection::caret(2));
        assert!(buffer.move_end(true));
        assert_eq!(buffer.selection(), Selection::range(2, 5));
        assert!(buffer.move_left(false));
        assert_eq!(buffer.selection(), Selection::caret(2));
        assert!(buffer.move_home(true));
        assert_eq!(buffer.selection(), Selection::range(2, 0));
    }

    #[test]
    fn deleting_selection_and_ime_surrounding_is_bounded() {
        let mut buffer = EditBuffer::from_source("abcdef");
        assert!(buffer.set_selection(1, 4));
        assert!(buffer.delete_backward());
        assert_eq!(buffer.text(), "aef");
        assert_eq!(buffer.caret(), 1);
        assert!(buffer.delete_ime_surrounding(10, 10));
        assert_eq!(buffer.text(), "");
        assert!(!buffer.delete_ime_surrounding(usize::MAX, usize::MAX));
    }

    #[test]
    fn templates_insert_valid_linear_syntax_and_place_caret() {
        let mut empty = EditBuffer::from_source("");
        assert!(empty.insert_template(Template::Fraction));
        assert_eq!(empty.text(), "()/()");
        assert_eq!(empty.caret(), 1);
        assert!(empty.insert_text("a"));
        assert_eq!(empty.text(), "(a)/()");

        let mut selected = EditBuffer::from_source("x");
        assert!(selected.select_all());
        assert!(selected.insert_template(Template::Fraction));
        assert_eq!(selected.text(), "(x)/()");
        assert_eq!(selected.caret(), selected.text().len() - 1);
        assert!(selected.insert_text("2"));
        assert_eq!(selected.text(), "(x)/(2)");

        assert!(
            mathcrab_parser::parse_statement(selected.text()).is_ok(),
            "filled fraction should parse"
        );

        let mut power = EditBuffer::from_source("x");
        assert!(power.select_all());
        assert!(power.insert_template(Template::Power));
        assert_eq!(power.text(), "(x)^()");
        assert_eq!(power.caret(), power.text().len() - 1);
        assert!(power.insert_text("2"));
        assert_eq!(power.text(), "(x)^(2)");
        assert!(mathcrab_parser::parse_statement(power.text()).is_ok());

        let mut empty_power = EditBuffer::from_source("");
        assert!(empty_power.insert_template(Template::Power));
        assert_eq!(empty_power.text(), "()^()");
        assert_eq!(empty_power.caret(), 1);

        let mut sqrt = EditBuffer::from_source("16");
        assert!(sqrt.select_all());
        assert!(sqrt.insert_template(Template::Sqrt));
        assert_eq!(sqrt.text(), "sqrt(16)");
        assert_eq!(sqrt.caret(), sqrt.text().len());
        assert!(mathcrab_parser::parse_statement(sqrt.text()).is_ok());

        let mut empty_sqrt = EditBuffer::from_source("");
        assert!(empty_sqrt.insert_template(Template::Sqrt));
        assert_eq!(empty_sqrt.text(), "sqrt()");
        assert_eq!(empty_sqrt.caret(), 5);

        let mut parens = EditBuffer::from_source("a+b");
        assert!(parens.select_all());
        assert!(parens.insert_template(Template::Parentheses));
        assert_eq!(parens.text(), "(a+b)");
        assert_eq!(parens.caret(), 5);
        let mut empty_parens = EditBuffer::from_source("");
        assert!(empty_parens.insert_template(Template::Parentheses));
        assert_eq!(empty_parens.text(), "()");
        assert_eq!(empty_parens.caret(), 1);
    }

    #[test]
    fn selection_clamping_is_idempotent() {
        let text = "aé🦀";
        let selection = Selection::range(100, 3).clamped(text);
        assert_eq!(selection.start(), 3);
        assert_eq!(selection.end(), text.len());
        let snapped = Selection::caret(2).clamped(text);
        assert_eq!(snapped.caret_offset(), 1);
        assert_eq!(
            Selection::caret(usize::MAX).clamped(text).caret_offset(),
            text.len()
        );
        assert_eq!(Selection::caret(6).clamped(text).caret_offset(), 7);
    }
}
