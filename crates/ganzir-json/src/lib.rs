//! Decode JSON from outside a plugin with [decode]. Each object must have
//! unique keys. Decoding works on the bytes supplied by the caller.
//!
//! ```
//! let body = ganzir_json::decode(br#"{"permissions":{"contents":"read"}}"#)?;
//! assert_eq!(body["permissions"]["contents"], "read");
//! # Ok::<(), ganzir_json::DecodeError>(())
//! ```

#![no_std]
#![forbid(unsafe_code)]
#![deny(missing_docs, rustdoc::broken_intra_doc_links)]

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::{cell::Cell, fmt};

use serde::Deserialize;
use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

/// Explains why an external JSON body could not be decoded.
#[derive(Debug)]
pub enum DecodeError {
    /// An object contained the same decoded key more than once.
    RepeatedKey,
    /// The parser could not read the body as JSON.
    Invalid(serde_json::Error),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RepeatedKey => f.write_str("JSON contains a repeated object key"),
            Self::Invalid(error) => error.fmt(f),
        }
    }
}

impl core::error::Error for DecodeError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::RepeatedKey => None,
            Self::Invalid(error) => Some(error),
        }
    }
}

/// Decodes a complete JSON value, requiring unique keys within every object.
///
/// # Examples
///
/// ```
/// use ganzir_json::{DecodeError, decode};
///
/// let answer = br#"{"grants":[{"contents":"write","contents":"read"}]}"#;
/// assert!(matches!(decode(answer), Err(DecodeError::RepeatedKey)));
/// ```
///
/// # Errors
///
/// Returns [DecodeError::RepeatedKey] when an object repeats a key after
/// decoding escapes. This error carries no key or value text.
/// Returns [DecodeError::Invalid] for parser errors, including trailing data.
pub fn decode(bytes: &[u8]) -> Result<Value, DecodeError> {
    let repeated = Cell::new(false);
    let mut decoder = serde_json::Deserializer::from_slice(bytes);
    let value = ReadValue(&repeated)
        .deserialize(&mut decoder)
        .map_err(|error| {
            if repeated.get() {
                DecodeError::RepeatedKey
            } else {
                DecodeError::Invalid(error)
            }
        })?;
    decoder.end().map_err(DecodeError::Invalid)?;
    Ok(value)
}

#[derive(Clone, Copy)]
struct ReadValue<'a>(&'a Cell<bool>);

impl<'de> DeserializeSeed<'de> for ReadValue<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, decoder: D) -> Result<Value, D::Error> {
        decoder.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ReadValue<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E: Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_i64<E: Error>(self, value: i64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E: Error>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_f64<E: Error>(self, value: f64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_str<E: Error>(self, value: &str) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_unit<E: Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(value) = seq.next_element_seed(self)? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut fields = Map::new();
        while let Some(key) = map.next_key_seed(ReadKey)? {
            let key = match key {
                Key::Object(key) => key,
                Key::Number => {
                    let number: String = map.next_value()?;
                    return number.parse().map(Value::Number).map_err(A::Error::custom);
                }
            };
            if fields.contains_key(&key) {
                self.0.set(true);
                return Err(A::Error::custom(DecodeError::RepeatedKey));
            }
            fields.insert(key, map.next_value_seed(self)?);
        }
        Ok(Value::Object(fields))
    }
}

// With arbitrary_precision enabled, serde_json passes a number through
// visit_map. Its synthetic key bypasses visit_newtype_struct, whereas
// actual object keys enter it even when they have the same text.
struct ReadKey;

enum Key {
    Object(String),
    Number,
}

impl<'de> DeserializeSeed<'de> for ReadKey {
    type Value = Key;

    fn deserialize<D: Deserializer<'de>>(self, decoder: D) -> Result<Key, D::Error> {
        decoder.deserialize_newtype_struct("JsonObjectKey", self)
    }
}

impl<'de> Visitor<'de> for ReadKey {
    type Value = Key;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object key")
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, decoder: D) -> Result<Key, D::Error> {
        String::deserialize(decoder).map(Key::Object)
    }

    fn visit_borrowed_str<E: Error>(self, _: &'de str) -> Result<Key, E> {
        Ok(Key::Number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_keys_compare_by_decoded_text_at_each_depth() {
        for input in [
            br#"{"a":1,"\u0061":2}"#.as_slice(),
            br#"[{"outer":{"a":1,"a":1}}]"#,
        ] {
            assert!(matches!(decode(input), Err(DecodeError::RepeatedKey)));
        }
    }

    #[test]
    fn serde_jsons_number_marker_is_also_a_valid_object_key() -> Result<(), DecodeError> {
        let key = "$serde_json::private::Number";
        let input = br#"{"$serde_json::private::Number":"17.5"}"#;
        let value = decode(input)?;
        assert_eq!(value.get(key).and_then(Value::as_str), Some("17.5"));
        let repeated =
            br#"{"$serde_json::private::Number":"17.5","$serde_json::private::Number":"18.5"}"#;
        assert!(matches!(decode(repeated), Err(DecodeError::RepeatedKey)));
        Ok(())
    }

    #[test]
    fn valid_values_match_serde_json_and_trailing_data_fails() -> Result<(), DecodeError> {
        let input = br#"[{"a":null,"b":true},{"a":[-1,18446744073709551615,1.5,"text"]}]"#;
        assert_eq!(
            decode(input)?,
            serde_json::from_slice::<Value>(input).map_err(DecodeError::Invalid)?
        );
        assert!(matches!(decode(b"{} []"), Err(DecodeError::Invalid(_))));
        Ok(())
    }
}
