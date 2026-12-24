//! Worksheet variables by name.

use crate::label::NameLabel;
use crate::value::Value;

/// Map from names to values, tuned for the short names of worksheets.
///
/// Names of up to seven bytes fit into the key of a slot, so finding one takes
/// a multiplication and usually a single comparison, without touching the
/// stored string. Iteration follows the order of first definition.
#[derive(Debug, Default)]
pub(super) struct Variables {
    entries: Vec<(String, Value)>,
    /// Open-addressing index into `entries`; empty or a power of two long, and
    /// at most half full.
    slots: Vec<Slot>,
}

/// Entries a clone can take before it has to reallocate. Solvers clone the
/// worksheet once per evaluation to bind their unknowns.
const CLONE_HEADROOM: usize = 4;

/// Smallest index, so that small worksheets are not indexed again and again.
const MIN_SLOTS: usize = 16;

impl Clone for Variables {
    fn clone(&self) -> Self {
        let mut entries = Vec::with_capacity(self.entries.len() + CLONE_HEADROOM);
        entries.extend(self.entries.iter().cloned());
        Self {
            entries,
            slots: self.slots.clone(),
        }
    }
}

/// Key and position of an entry; key zero marks a free slot.
#[derive(Debug, Clone, Copy, Default)]
struct Slot {
    key: u64,
    /// Position in `entries`, with [`SETTING`] added for worksheet settings.
    index: usize,
}

/// Marks the slots of names that also control the worksheet, out of the range
/// of every position.
const SETTING: usize = 1 << (usize::BITS - 1);

/// Marks keys that are hashes of names too long to store.
const HASHED: u64 = 1 << 63;

/// Never zero, and equal for equal names. Keys without [`HASHED`] identify the
/// name completely.
#[inline]
fn key_of(name: &str) -> u64 {
    let bytes = name.as_bytes();
    let length = bytes.len();
    let packed = match bytes {
        [] => return HASHED,
        [first, .., last] if length < 4 => {
            u64::from(*first) | u64::from(bytes[length / 2]) << 8 | u64::from(*last) << 16
        }
        [only] => u64::from(*only),
        _ if length < 8 => {
            let word = |chunk: Option<&[u8; 4]>| chunk.map_or(0, |c| u32::from_le_bytes(*c));
            let (head, tail) = (word(bytes.first_chunk()), word(bytes.last_chunk()));
            u64::from(head) | u64::from(tail) << (8 * (length - 4))
        }
        _ => {
            let (words, rest) = bytes.as_chunks::<8>();
            let mix = |hash: u64, word: u64| (hash.rotate_left(5) ^ word).wrapping_mul(SPREAD);
            let hash = words.iter().fold(length as u64, |hash, word| {
                mix(hash, u64::from_le_bytes(*word))
            });
            let rest = rest
                .iter()
                .fold(0, |word, byte| word << 8 | u64::from(*byte));
            return mix(hash, rest) | HASHED;
        }
    };
    packed | (length as u64) << 56
}

/// Odd multiplier whose high product bits depend on every key bit.
const SPREAD: u64 = 0x9e37_79b9_7f4a_7c15;

impl Variables {
    /// Take out the definitions of `base` with any label.
    pub(super) fn remove(&mut self, base: &str) {
        if !self
            .entries
            .iter()
            .any(|(name, _)| NameLabel::base(name) == base)
        {
            return;
        }
        let entries = std::mem::take(self).entries;
        for (name, value) in entries {
            if NameLabel::base(&name) != base {
                self.insert(name, value);
            }
        }
    }

    /// Slot of a name: the one holding it, or the free one where it belongs.
    #[inline]
    fn find(&self, key: u64, name: &str) -> Option<(usize, Slot)> {
        let mask = self.slots.len().checked_sub(1)?;
        let mut position = (key.wrapping_mul(SPREAD) >> 32) as usize & mask;
        loop {
            let slot = *self.slots.get(position)?;
            if slot.key == key
                && (key & HASHED == 0 || self.entries[slot.index & !SETTING].0 == name)
                || slot.key == 0
            {
                return Some((position, slot));
            }
            position = (position + 1) & mask;
        }
    }

    #[inline]
    fn index_of(&self, name: &str) -> Option<usize> {
        let (_, slot) = self.find(key_of(name), name)?;
        (slot.key != 0).then_some(slot.index & !SETTING)
    }

    /// Value of a name that is neither a worksheet setting nor unbound.
    #[inline(always)]
    pub(super) fn get_plain(&self, name: &str) -> Option<&Value> {
        let (_, slot) = self.find(key_of(name), name)?;
        if slot.key == 0 {
            return None;
        }
        // Settings are out of bounds.
        self.entries.get(slot.index).map(|(_, value)| value)
    }

    #[inline]
    pub(super) fn get(&self, name: &str) -> Option<&Value> {
        self.entries
            .get(self.index_of(name)?)
            .map(|(_, value)| value)
    }

    pub(super) fn get_mut(&mut self, name: &str) -> Option<&mut Value> {
        let index = self.index_of(name)?;
        Some(&mut self.entries[index].1)
    }

    #[inline]
    pub(super) fn contains(&self, name: &str) -> bool {
        self.index_of(name).is_some()
    }

    /// Whether any definition of `base` carries a label.
    pub(super) fn has_label(&self, base: &str) -> bool {
        let mut labels = NameLabel::ALL.iter();
        labels.any(|label| self.contains(&label.apply(base)))
    }

    pub(super) fn insert(&mut self, name: String, value: Value) {
        if let Some(slot) = self.get_mut(&name) {
            *slot = value;
            return;
        }
        self.entries.push((name, value));
        if self.entries.len() * 2 > self.slots.len() {
            let capacity = (self.entries.len() * 4).next_power_of_two().max(MIN_SLOTS);
            self.slots.clear();
            self.slots.resize(capacity, Slot::default());
            for index in 0..self.entries.len() {
                self.index_entry(index);
            }
        } else {
            self.index_entry(self.entries.len() - 1);
        }
    }

    fn index_entry(&mut self, index: usize) {
        let name = self.entries[index].0.as_str();
        let key = key_of(name);
        if let Some((position, _)) = self.find(key, name) {
            let setting = matches!(name, "ORIGIN" | "TOL" | "CTOL");
            let index = if setting { index | SETTING } else { index };
            self.slots[position] = Slot { key, index };
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.entries.iter().map(|(name, value)| (name, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::numeric::Number;

    fn number(x: usize) -> Value {
        Value::Number(Number::Real(x as f64))
    }

    #[test]
    fn names_of_every_length_stay_apart() {
        let mut variables = Variables::default();
        assert!(variables.get("x").is_none());
        let mut names: Vec<String> = (0..400).map(|i| format!("v{i}")).collect();
        for length in 0..24 {
            for first in ["a", "b", "ä"] {
                names.push(format!("{first}{}", "x".repeat(length)));
                names.push(format!("{}{first}", "y".repeat(length + 1)));
            }
        }
        names.push(String::new());
        for (index, name) in names.iter().enumerate() {
            assert!(!variables.contains(name), "{name}");
            variables.insert(name.clone(), number(index));
        }
        for (index, name) in names.iter().enumerate() {
            assert_eq!(variables.get(name), Some(&number(index)), "{name}");
        }
        assert!(variables.get("missing").is_none());
        assert!(variables.get("a_name_that_is_missing").is_none());
        assert!(variables.iter().map(|(name, _)| name).eq(&names));
    }

    #[test]
    fn settings_are_not_plain_variables() {
        let mut variables = Variables::default();
        for (index, name) in ["ORIGIN", "x", "TOL", "CTOL"].into_iter().enumerate() {
            variables.insert(name.into(), number(index));
            variables.insert(name.into(), number(index + 10));
            assert_eq!(variables.get(name), Some(&number(index + 10)));
        }
        assert_eq!(variables.get_plain("x"), Some(&number(11)));
        for name in ["ORIGIN", "TOL", "CTOL", "y"] {
            assert_eq!(variables.get_plain(name), None, "{name}");
        }
    }

    #[test]
    fn insert_replaces_in_place() {
        let mut variables = Variables::default();
        variables.insert("a".into(), number(1));
        variables.insert("b".into(), number(2));
        variables.insert("a".into(), number(3));
        assert_eq!(variables.get("a"), Some(&number(3)));
        assert_eq!(variables.iter().count(), 2);
    }
}
