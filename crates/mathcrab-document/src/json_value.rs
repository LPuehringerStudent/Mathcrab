//! Strict JSON tree that borrows from the source text.
//!
//! Worksheets are read through this tree instead of [`serde_json::Value`]: it
//! rejects duplicate keys and deep nesting while parsing, and it neither
//! copies unescaped strings nor allocates each array and object separately:
//! all of them live in one arena.

use std::collections::HashSet;
use std::fmt;

use bumpalo::Bump;
use serde::Deserializer;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::Number;

/// Objects up to this size are searched linearly.
const SMALL_OBJECT: usize = 16;

/// A JSON value.
#[derive(Debug, Clone)]
pub(crate) enum JsonValue<'a> {
    Null,
    Bool(bool),
    Number(Number),
    String(&'a str),
    Array(&'a [JsonValue<'a>]),
    Object(JsonObject<'a>),
}

type Entry<'a> = (&'a str, JsonValue<'a>);

/// A JSON object. Entries keep their source order up to [`SMALL_OBJECT`] and
/// are sorted by key beyond.
#[derive(Debug, Clone, Copy)]
pub(crate) struct JsonObject<'a>(&'a [Entry<'a>]);

impl<'a> JsonObject<'a> {
    pub(crate) fn get(&self, key: &str) -> Option<&'a JsonValue<'a>> {
        let entries = self.0;
        if entries.len() <= SMALL_OBJECT {
            return entries
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value);
        }
        let index = entries
            .binary_search_by(|(name, _)| (*name).cmp(key))
            .ok()?;
        Some(&entries[index].1)
    }

    /// Keys in no particular order.
    pub(crate) fn keys(&self) -> impl Iterator<Item = &'a str> {
        self.0.iter().map(|(name, _)| *name)
    }

    pub(crate) fn to_serde(self) -> serde_json::Map<String, serde_json::Value> {
        self.0
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_serde()))
            .collect()
    }
}

impl<'a> JsonValue<'a> {
    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub(crate) fn as_u64(&self) -> Option<u64> {
        self.as_number()?.as_u64()
    }

    pub(crate) fn as_i64(&self) -> Option<i64> {
        self.as_number()?.as_i64()
    }

    pub(crate) fn as_f64(&self) -> Option<f64> {
        self.as_number()?.as_f64()
    }

    fn as_number(&self) -> Option<&Number> {
        match self {
            Self::Number(number) => Some(number),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn as_array(&self) -> Option<&'a [JsonValue<'a>]> {
        match self {
            Self::Array(values) => Some(values),
            _ => None,
        }
    }

    pub(crate) fn as_object(&self) -> Option<&JsonObject<'a>> {
        match self {
            Self::Object(object) => Some(object),
            _ => None,
        }
    }

    pub(crate) fn to_serde(&self) -> serde_json::Value {
        match self {
            Self::Null => serde_json::Value::Null,
            Self::Bool(value) => serde_json::Value::Bool(*value),
            Self::Number(number) => serde_json::Value::Number(number.clone()),
            Self::String(text) => serde_json::Value::String(text.to_string()),
            Self::Array(values) => {
                serde_json::Value::Array(values.iter().map(Self::to_serde).collect())
            }
            Self::Object(object) => serde_json::Value::Object(object.to_serde()),
        }
    }
}

/// Detects duplicate keys while the entries of an object are read.
#[derive(Default)]
struct SeenKeys<'a> {
    /// Only filled for large objects, where comparing every pair is slow.
    large: Option<HashSet<&'a str>>,
}

impl<'a> SeenKeys<'a> {
    /// Whether `key` repeats one of the `earlier` entries.
    fn is_repeated(&mut self, earlier: &[Entry<'a>], key: &'a str) -> bool {
        if earlier.len() < SMALL_OBJECT {
            return earlier.iter().any(|(name, _)| *name == key);
        }
        let names = || earlier.iter().map(|(name, _)| *name).collect();
        !self.large.get_or_insert_with(names).insert(key)
    }
}

/// Parse `text` into `arena`, allowing `max_depth` nested arrays and objects.
pub(crate) fn parse_strict<'a>(
    text: &'a str,
    max_depth: usize,
    arena: &'a Bump,
) -> Result<JsonValue<'a>, serde_json::Error> {
    if let Some(value) = Scanner::parse(text, max_depth, arena) {
        return Ok(value);
    }
    // Not valid: `serde_json` explains what is wrong and where.
    validate(text, max_depth)?;
    Err(de::Error::custom("unsupported JSON document"))
}

/// Fast parser for valid documents.
///
/// It gives up with `None` on anything it does not accept, so it never needs
/// to describe an error.
struct Scanner<'a> {
    text: &'a str,
    position: usize,
    max_depth: usize,
    arena: &'a Bump,
    /// Finished children of every open array and object, innermost last.
    values: Vec<JsonValue<'a>>,
    entries: Vec<Entry<'a>>,
}

impl<'a> Scanner<'a> {
    fn parse(text: &'a str, max_depth: usize, arena: &'a Bump) -> Option<JsonValue<'a>> {
        let mut scanner = Self {
            text,
            position: 0,
            max_depth,
            arena,
            values: Vec::new(),
            entries: Vec::new(),
        };
        let value = scanner.value(1)?;
        scanner.skip_whitespace();
        (scanner.position == text.len()).then_some(value)
    }

    #[inline]
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.position).copied()
    }

    #[inline]
    fn skip_whitespace(&mut self) {
        while let Some(b' ' | b'\n' | b'\t' | b'\r') = self.peek() {
            self.position += 1;
        }
    }

    /// Consume `byte` if it comes next.
    #[inline]
    fn accept(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.position += usize::from(found);
        found
    }

    fn value(&mut self, depth: usize) -> Option<JsonValue<'a>> {
        self.skip_whitespace();
        match self.peek()? {
            b'"' => self.string().map(JsonValue::String),
            b'{' => self.object(depth),
            b'[' => self.array(depth),
            b't' => self.literal("true", JsonValue::Bool(true)),
            b'f' => self.literal("false", JsonValue::Bool(false)),
            b'n' => self.literal("null", JsonValue::Null),
            _ => self.number().map(JsonValue::Number),
        }
    }

    fn literal(&mut self, name: &str, value: JsonValue<'a>) -> Option<JsonValue<'a>> {
        let rest = &self.text.as_bytes()[self.position..];
        self.position += name.len();
        rest.starts_with(name.as_bytes()).then_some(value)
    }

    #[inline(never)]
    fn array(&mut self, depth: usize) -> Option<JsonValue<'a>> {
        if depth > self.max_depth {
            return None;
        }
        self.position += 1;
        self.skip_whitespace();
        if self.accept(b']') {
            return Some(JsonValue::Array(&[]));
        }
        let first = self.values.len();
        loop {
            let value = self.value(depth + 1)?;
            self.values.push(value);
            self.skip_whitespace();
            if self.accept(b']') {
                let values = self.values.drain(first..);
                return Some(JsonValue::Array(self.arena.alloc_slice_fill_iter(values)));
            }
            if !self.accept(b',') {
                return None;
            }
        }
    }

    #[inline(never)]
    fn object(&mut self, depth: usize) -> Option<JsonValue<'a>> {
        if depth > self.max_depth {
            return None;
        }
        self.position += 1;
        self.skip_whitespace();
        if self.accept(b'}') {
            return Some(JsonValue::Object(JsonObject(&[])));
        }
        let first = self.entries.len();
        let mut seen = SeenKeys::default();
        loop {
            self.skip_whitespace();
            let key = self.string()?;
            if seen.is_repeated(&self.entries[first..], key) {
                return None;
            }
            self.skip_whitespace();
            if !self.accept(b':') {
                return None;
            }
            let value = self.value(depth + 1)?;
            self.entries.push((key, value));
            self.skip_whitespace();
            if self.accept(b'}') {
                let entries = self.entries.drain(first..);
                let entries = self.arena.alloc_slice_fill_iter(entries);
                if entries.len() > SMALL_OBJECT {
                    entries.sort_unstable_by_key(|(name, _)| *name);
                }
                return Some(JsonValue::Object(JsonObject(entries)));
            }
            if !self.accept(b',') {
                return None;
            }
        }
    }

    fn string(&mut self) -> Option<&'a str> {
        if !self.accept(b'"') {
            return None;
        }
        let start = self.position;
        let mut has_escapes = false;
        loop {
            match self.peek()? {
                b'"' => break,
                b'\\' => {
                    has_escapes = true;
                    self.position += 2;
                }
                0..0x20 => return None,
                _ => self.position += 1,
            }
        }
        let end = self.position;
        self.position += 1;
        if has_escapes {
            let quoted = self.text.get(start - 1..end + 1)?;
            let text: String = serde_json::from_str(quoted).ok()?;
            return Some(self.arena.alloc_str(&text));
        }
        self.text.get(start..end)
    }

    fn digits(&mut self) -> usize {
        let start = self.position;
        while let Some(b'0'..=b'9') = self.peek() {
            self.position += 1;
        }
        self.position - start
    }

    fn number(&mut self) -> Option<Number> {
        /// Integers of up to this many digits fit every integer type.
        const SAFE_DIGITS: usize = 18;
        let start = self.position;
        let is_negative = self.accept(b'-');
        let has_leading_zero = self.peek() == Some(b'0');
        let digits = self.digits();
        if digits == 0 || (has_leading_zero && digits > 1) {
            return None;
        }
        let mut is_integer = true;
        if self.accept(b'.') {
            is_integer = false;
            if self.digits() == 0 {
                return None;
            }
        }
        if self.accept(b'e') || self.accept(b'E') {
            is_integer = false;
            if !self.accept(b'-') {
                self.accept(b'+');
            }
            if self.digits() == 0 {
                return None;
            }
        }
        let text = self.text.get(start..self.position)?;
        if !is_integer {
            return Number::from_f64(text.parse().ok()?);
        }
        if is_negative || digits > SAFE_DIGITS {
            return serde_json::from_str(text).ok();
        }
        text.parse::<u64>().ok().map(Number::from)
    }
}

/// Check `text` like [`Scanner`], describing the first problem.
fn validate(text: &str, max_depth: usize) -> Result<(), serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    deserializer.disable_recursion_limit();
    let seed = Validator {
        depth: 1,
        max_depth,
    };
    seed.deserialize(&mut deserializer)?;
    deserializer.end()
}

#[derive(Clone, Copy)]
struct Validator {
    depth: usize,
    max_depth: usize,
}

impl Validator {
    /// Seed for the children of this array or object.
    fn child<E: de::Error>(self) -> Result<Self, E> {
        if self.depth > self.max_depth {
            return Err(E::custom(format!(
                "JSON nesting exceeds maximum depth {}",
                self.max_depth
            )));
        }
        Ok(Self {
            depth: self.depth + 1,
            ..self
        })
    }
}

impl<'de> DeserializeSeed<'de> for Validator {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Validator {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let child = self.child()?;
        while seq.next_element_seed(child)?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let child = self.child()?;
        let mut seen = HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if seen.contains(&key) {
                return Err(de::Error::custom(format!("duplicate object key {key:?}")));
            }
            seen.insert(key);
            map.next_value_seed(child)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_serde_json_and_borrows_plain_strings() {
        let arena = Bump::new();
        let text = r#"{"b":[1,-2,2.5,true,null],"a":"plain","c":{"e\n":"\u00e9"}}"#;
        let value = parse_strict(text, 8, &arena).unwrap();
        assert_eq!(
            value.to_serde(),
            serde_json::from_str::<serde_json::Value>(text).unwrap()
        );
        let object = value.as_object().unwrap();
        let Some(JsonValue::String(plain)) = object.get("a") else {
            panic!("expected a string");
        };
        assert!(text.as_bytes().as_ptr_range().contains(&plain.as_ptr()));
    }

    #[test]
    fn duplicate_keys_are_rejected_in_small_and_large_objects() {
        let arena = Bump::new();
        for size in [2, SMALL_OBJECT, SMALL_OBJECT + 1, 100] {
            let fields: Vec<String> = (0..size).map(|index| format!("\"k{index}\":0")).collect();
            let unique = format!("{{{}}}", fields.join(","));
            let value = parse_strict(&unique, 1, &arena).unwrap();
            let object = value.as_object().unwrap();
            assert!(fields.iter().enumerate().all(|(index, _)| {
                object.get(&format!("k{index}")).is_some() && object.get("missing").is_none()
            }));
            for repeated in [0, size - 1] {
                let text = format!("{{{},\"k{repeated}\":1}}", fields.join(","));
                let error = parse_strict(&text, 1, &arena).unwrap_err().to_string();
                assert!(error.contains(&format!("duplicate object key \"k{repeated}\"")));
            }
        }
    }

    #[test]
    fn both_parsers_accept_the_same_documents() {
        let arena = Bump::new();
        for text in [
            "0",
            "-0",
            "-0.0",
            "00",
            "01",
            "-",
            "1.",
            ".5",
            "1.5e3",
            "1E-7",
            "1e",
            "1e+",
            "1e400",
            "-12",
            "123456789012345678",
            "18446744073709551615",
            "18446744073709551616",
            "-9223372036854775809",
            "0.1",
            "5e-324",
            "true",
            "tru",
            "trues",
            "null",
            "nul",
            "",
            " [ ] ",
            "[1,]",
            "[,1]",
            "[1 2]",
            "[1",
            "{}",
            "{\"a\"}",
            "{\"a\":1,}",
            "{a:1}",
            "{\"a\":1,\"\\u0061\":2}",
            "\"\\ud83d\\ude00\"",
            "\"\\ud83d\"",
            "\"\\x\"",
            "\"\\",
            "\"\\\"",
            "\"é\\é\"",
            "\"é\\n\"",
            "\"a\tb\"",
            "\"\u{7f}\"",
            "\"open",
            "1 1",
            "\u{a0}1",
            "[[[[1]]]]",
            "{\"a\":[{\"b\":[1]}]}",
        ] {
            let fast = Scanner::parse(text, 3, &arena).map(|value| value.to_serde());
            let reference = validate(text, 3)
                .ok()
                .map(|()| serde_json::from_str::<serde_json::Value>(text).unwrap());
            assert_eq!(format!("{fast:?}"), format!("{reference:?}"), "{text:?}");
        }
    }

    #[test]
    fn nesting_is_limited() {
        let arena = Bump::new();
        assert!(parse_strict("[[[]]]", 3, &arena).is_ok());
        let error = parse_strict("[[[]]]", 2, &arena).unwrap_err().to_string();
        assert!(error.contains("JSON nesting exceeds maximum depth 2"));
    }
}
