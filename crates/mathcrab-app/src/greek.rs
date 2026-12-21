//! Latin-to-Greek letter conversion for Mathcad's `Ctrl+G` shortcut.
//!
//! Uses the standard Symbol-font keyboard mapping where each Latin letter maps
//! bijectively to its corresponding Greek letter (for example `p` ↔ `π`,
//! `q` ↔ `θ`, `D` ↔ `Δ`, `W` ↔ `Ω`). This module is pure and has no GUI
//! toolkit dependency.

/// Bidirectional Latin-to-Greek mapping table following the standard
/// Symbol-font convention (24 lowercase + 24 uppercase Greek letters).
const GREEK_MAP: &[(char, char)] = &[
    // Lowercase
    ('a', 'α'),
    ('b', 'β'),
    ('g', 'γ'),
    ('d', 'δ'),
    ('e', 'ε'),
    ('z', 'ζ'),
    ('h', 'η'),
    ('q', 'θ'),
    ('i', 'ι'),
    ('k', 'κ'),
    ('l', 'λ'),
    ('m', 'μ'),
    ('n', 'ν'),
    ('x', 'ξ'),
    ('o', 'ο'),
    ('p', 'π'),
    ('r', 'ρ'),
    ('s', 'σ'),
    ('t', 'τ'),
    ('u', 'υ'),
    ('f', 'φ'),
    ('c', 'χ'),
    ('y', 'ψ'),
    ('w', 'ω'),
    // Uppercase
    ('A', 'Α'),
    ('B', 'Β'),
    ('G', 'Γ'),
    ('D', 'Δ'),
    ('E', 'Ε'),
    ('Z', 'Ζ'),
    ('H', 'Η'),
    ('Q', 'Θ'),
    ('I', 'Ι'),
    ('K', 'Κ'),
    ('L', 'Λ'),
    ('M', 'Μ'),
    ('N', 'Ν'),
    ('X', 'Ξ'),
    ('O', 'Ο'),
    ('P', 'Π'),
    ('R', 'Ρ'),
    ('S', 'Σ'),
    ('T', 'Τ'),
    ('U', 'Υ'),
    ('F', 'Φ'),
    ('C', 'Χ'),
    ('Y', 'Ψ'),
    ('W', 'Ω'),
];

/// Convert a Latin letter to its corresponding Greek letter under the
/// Symbol-font `Ctrl+G` convention.
///
/// Returns `None` for characters without a mapping (such as `j`, `v`, digits,
/// or punctuation).
pub fn latin_to_greek(ch: char) -> Option<char> {
    GREEK_MAP
        .iter()
        .find_map(|&(latin, greek)| (latin == ch).then_some(greek))
}

/// Convert a Greek letter back to its corresponding Latin key under the
/// Symbol-font `Ctrl+G` convention.
///
/// Returns `None` for characters not in the mapping.
pub fn greek_to_latin(ch: char) -> Option<char> {
    GREEK_MAP
        .iter()
        .find_map(|&(latin, greek)| (greek == ch).then_some(latin))
}

/// Toggle a single character between Latin and Greek.
///
/// Converts a mapped Latin letter to Greek, or a mapped Greek letter back to
/// Latin. Returns `None` if `ch` is not in the mapping.
pub fn toggle_greek_char(ch: char) -> Option<char> {
    latin_to_greek(ch).or_else(|| greek_to_latin(ch))
}

/// Toggle the trailing character of `s` between Latin and Greek.
///
/// If the last character of `s` is a mapped Latin letter, returns a new string
/// with that character replaced by its Greek equivalent. If it is a mapped
/// Greek letter, replaces it with its Latin equivalent. Returns `None` when
/// `s` is empty or its trailing character has no mapping.
pub fn toggle_greek_at_end(s: &str) -> Option<String> {
    let last = s.chars().next_back()?;
    let toggled = toggle_greek_char(last)?;
    let prefix_len = s.len() - last.len_utf8();
    let mut out = String::with_capacity(prefix_len + toggled.len_utf8());
    out.push_str(&s[..prefix_len]);
    out.push(toggled);
    Some(out)
}

/// Toggle the character immediately preceding `char_offset` in `s` between
/// Latin and Greek.
///
/// `char_offset` is a 0-based Unicode scalar index (matching a text caret
/// position). Returns `None` if `char_offset == 0`, exceeds `s.chars().count()`,
/// or the character at `char_offset - 1` has no mapping.
pub fn toggle_greek_before_offset(s: &str, char_offset: usize) -> Option<String> {
    if char_offset == 0 {
        return None;
    }
    let target_index = char_offset - 1;
    let (byte_start, ch) = s.char_indices().nth(target_index)?;
    let toggled = toggle_greek_char(ch)?;
    let byte_end = byte_start + ch.len_utf8();
    let mut out = String::with_capacity(s.len() - ch.len_utf8() + toggled.len_utf8());
    out.push_str(&s[..byte_start]);
    out.push(toggled);
    out.push_str(&s[byte_end..]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowercase_latin_to_greek_complete() {
        let expected = [
            ('a', 'α'),
            ('b', 'β'),
            ('g', 'γ'),
            ('d', 'δ'),
            ('e', 'ε'),
            ('z', 'ζ'),
            ('h', 'η'),
            ('q', 'θ'),
            ('i', 'ι'),
            ('k', 'κ'),
            ('l', 'λ'),
            ('m', 'μ'),
            ('n', 'ν'),
            ('x', 'ξ'),
            ('o', 'ο'),
            ('p', 'π'),
            ('r', 'ρ'),
            ('s', 'σ'),
            ('t', 'τ'),
            ('u', 'υ'),
            ('f', 'φ'),
            ('c', 'χ'),
            ('y', 'ψ'),
            ('w', 'ω'),
        ];
        for (latin, greek) in expected {
            assert_eq!(latin_to_greek(latin), Some(greek));
            assert_eq!(greek_to_latin(greek), Some(latin));
        }
    }

    #[test]
    fn uppercase_latin_to_greek_symbol_convention() {
        let expected = [
            ('A', 'Α'),
            ('B', 'Β'),
            ('G', 'Γ'),
            ('D', 'Δ'),
            ('E', 'Ε'),
            ('Z', 'Ζ'),
            ('H', 'Η'),
            ('Q', 'Θ'),
            ('I', 'Ι'),
            ('K', 'Κ'),
            ('L', 'Λ'),
            ('M', 'Μ'),
            ('N', 'Ν'),
            ('X', 'Ξ'),
            ('O', 'Ο'),
            ('P', 'Π'),
            ('R', 'Ρ'),
            ('S', 'Σ'),
            ('T', 'Τ'),
            ('U', 'Υ'),
            ('F', 'Φ'),
            ('C', 'Χ'),
            ('Y', 'Ψ'),
            ('W', 'Ω'),
        ];
        for (latin, greek) in expected {
            assert_eq!(latin_to_greek(latin), Some(greek));
            assert_eq!(greek_to_latin(greek), Some(latin));
        }
    }

    #[test]
    fn unmapped_characters_return_none() {
        for ch in ['j', 'v', 'J', 'V', '0', '9', '+', '_', ' '] {
            assert_eq!(latin_to_greek(ch), None);
            assert_eq!(greek_to_latin(ch), None);
            assert_eq!(toggle_greek_char(ch), None);
        }
    }

    #[test]
    fn toggle_greek_at_end_round_trips() {
        assert_eq!(toggle_greek_at_end("p").as_deref(), Some("π"));
        assert_eq!(toggle_greek_at_end("π").as_deref(), Some("p"));
        assert_eq!(toggle_greek_at_end("2W").as_deref(), Some("2Ω"));
        assert_eq!(toggle_greek_at_end("2Ω").as_deref(), Some("2W"));
        assert_eq!(toggle_greek_at_end("alpha_q").as_deref(), Some("alpha_θ"));
        assert_eq!(toggle_greek_at_end(""), None);
        assert_eq!(toggle_greek_at_end("x1"), None);
    }

    #[test]
    fn toggle_greek_before_offset_handles_middle_of_token() {
        assert_eq!(toggle_greek_before_offset("p0", 1).as_deref(), Some("π0"));
        assert_eq!(toggle_greek_before_offset("π0", 1).as_deref(), Some("p0"));
        assert_eq!(toggle_greek_before_offset("abc", 0), None);
        assert_eq!(toggle_greek_before_offset("abc", 4), None);
        assert_eq!(toggle_greek_before_offset("v0", 1), None);
    }
}
