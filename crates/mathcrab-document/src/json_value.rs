//! Strict JSON tree that borrows from the source text.
//!
//! Worksheets are read through this tree instead of [`serde_json::Value`]: it
//! rejects duplicate keys and deep nesting while parsing, and it neither
//! copies unescaped strings nor allocates a search tree for each object.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;

use serde::Deserializer;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::Number;

/// Objects up to this size are searched linearly.
const SMALL_OBJECT: usize = 16;

/// A JSON value.
#[derive(Debug)]
pub(crate) enum JsonValue<'a> {
    Null,
    Bool(bool),
    Number(Number),
    String(Cow<'a, str>),
    Array(Vec<JsonValue<'a>>),
    Object(JsonObject<'a>),
}

/// A JSON object whose entries are sorted by key.
#[derive(Debug)]
pub(crate) struct JsonObject<'a>(Vec<(Cow<'a, str>, JsonValue<'a>)>);

impl<'a> JsonObject<'a> {
    pub(crate) fn get(&self, key: &str) -> Option<&JsonValue<'a>> {
        if self.0.len() <= SMALL_OBJECT {
            return self
                .0
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value);
        }
        let index = self
            .0
            .binary_search_by(|(name, _)| name.as_ref().cmp(key))
            .ok()?;
        Some(&self.0[index].1)
    }

    /// Keys in ascending order.
    pub(crate) fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, _)| name.as_ref())
    }

    pub(crate) fn to_serde(&self) -> serde_json::Map<String, serde_json::Value> {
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

    pub(crate) fn as_array(&self) -> Option<&Vec<JsonValue<'a>>> {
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

/// Parse `text`, allowing `max_depth` nested arrays and objects.
pub(crate) fn parse_strict(
    text: &str,
    max_depth: usize,
) -> Result<JsonValue<'_>, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_str(text);
    deserializer.disable_recursion_limit();
    let value = ValueSeed {
        depth: 1,
        max_depth,
    }
    .deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(value)
}

#[derive(Clone, Copy)]
struct ValueSeed {
    depth: usize,
    max_depth: usize,
}

impl ValueSeed {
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

impl<'de> DeserializeSeed<'de> for ValueSeed {
    type Value = JsonValue<'de>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ValueSeed {
    type Value = JsonValue<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(JsonValue::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(JsonValue::Number(Number::from(value)))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(JsonValue::Number(Number::from(value)))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
        Number::from_f64(value)
            .map(JsonValue::Number)
            .ok_or_else(|| E::custom("non-finite JSON number"))
    }

    fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Self::Value, E> {
        Ok(JsonValue::String(Cow::Borrowed(value)))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(JsonValue::String(Cow::Owned(value.to_string())))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(JsonValue::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let child = self.child()?;
        let mut values = Vec::new();
        while let Some(value) = seq.next_element_seed(child)? {
            values.push(value);
        }
        Ok(JsonValue::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let child = self.child()?;
        let mut entries: Vec<(Cow<'de, str>, JsonValue<'de>)> = Vec::new();
        // Only filled for large objects, where comparing every pair is slow.
        let mut seen: HashSet<Cow<'de, str>> = HashSet::new();
        while let Some(key) = map.next_key_seed(KeySeed)? {
            if entries.len() == SMALL_OBJECT {
                seen.extend(entries.iter().map(|(name, _)| name.clone()));
            }
            let duplicate = if entries.len() < SMALL_OBJECT {
                entries.iter().any(|(name, _)| *name == key)
            } else {
                !seen.insert(key.clone())
            };
            if duplicate {
                return Err(de::Error::custom(format!("duplicate object key {key:?}")));
            }
            entries.push((key, map.next_value_seed(child)?));
        }
        entries.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
        Ok(JsonValue::Object(JsonObject(entries)))
    }
}

/// Reads an object key, borrowing it unless it contains escapes.
struct KeySeed;

impl<'de> DeserializeSeed<'de> for KeySeed {
    type Value = Cow<'de, str>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_str(self)
    }
}

impl<'de> Visitor<'de> for KeySeed {
    type Value = Cow<'de, str>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a string")
    }

    fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Self::Value, E> {
        Ok(Cow::Borrowed(value))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(Cow::Owned(value.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_serde_json_and_borrows_plain_strings() {
        let text = r#"{"b":[1,-2,2.5,true,null],"a":"plain","c":{"e\n":"\u00e9"}}"#;
        let value = parse_strict(text, 8).unwrap();
        assert_eq!(
            value.to_serde(),
            serde_json::from_str::<serde_json::Value>(text).unwrap()
        );
        let object = value.as_object().unwrap();
        assert_eq!(object.keys().collect::<Vec<_>>(), ["a", "b", "c"]);
        assert!(matches!(
            object.get("a"),
            Some(JsonValue::String(Cow::Borrowed("plain")))
        ));
    }

    #[test]
    fn duplicate_keys_are_rejected_in_small_and_large_objects() {
        for size in [2, SMALL_OBJECT, SMALL_OBJECT + 1, 100] {
            let fields: Vec<String> = (0..size).map(|index| format!("\"k{index}\":0")).collect();
            let unique = format!("{{{}}}", fields.join(","));
            let value = parse_strict(&unique, 1).unwrap();
            let object = value.as_object().unwrap();
            assert!(fields.iter().enumerate().all(|(index, _)| {
                object.get(&format!("k{index}")).is_some() && object.get("missing").is_none()
            }));
            for repeated in [0, size - 1] {
                let text = format!("{{{},\"k{repeated}\":1}}", fields.join(","));
                let error = parse_strict(&text, 1).unwrap_err().to_string();
                assert!(error.contains(&format!("duplicate object key \"k{repeated}\"")));
            }
        }
    }

    #[test]
    fn nesting_is_limited() {
        assert!(parse_strict("[[[]]]", 3).is_ok());
        let error = parse_strict("[[[]]]", 2).unwrap_err().to_string();
        assert!(error.contains("JSON nesting exceeds maximum depth 2"));
    }
}
