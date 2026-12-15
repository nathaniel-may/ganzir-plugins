//! The one-key table a [`SecretRef`](crate::SecretRef) and a
//! [`Derived`](crate::Derived) are written as, `{ <key> = "<command>" }`,
//! and the refusal of every other value, which never repeats it.

use alloc::string::String;
use core::fmt;

use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, Visitor};

/// Reads `{ <key> = "<command>" }` and gives the command. Every other
/// value is refused with `how`, which says how to write one, and never
/// repeats the value it was given.
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
    deserializer: D,
    key: &'static str,
    how: &'static str,
) -> Result<String, D::Error> {
    deserializer.deserialize_map(Table { key, how })
}

/// Accepts only a table with the one key.
struct Table {
    key: &'static str,
    how: &'static str,
}

fn refuse<T, E: de::Error>(how: &'static str) -> Result<T, E> {
    Err(E::custom(how))
}

impl<'de> Visitor<'de> for Table {
    type Value = String;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.how)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        // A key that isn't a string is refused like a command that isn't
        // one, so it isn't shown either.
        match map.next_key_seed(Command { how: self.how })? {
            Some(key) if key == self.key => {}
            // The value of any other key is never read, so never shown.
            _ => return refuse(self.how),
        }
        let command = map.next_value_seed(Command { how: self.how })?;
        if map.next_key::<de::IgnoredAny>()?.is_some() {
            return refuse(self.how);
        }
        Ok(command)
    }

    // Each of these would otherwise print the value in serde's
    // "invalid type" message.
    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
        refuse(self.how)
    }
    fn visit_bytes<E: de::Error>(self, _: &[u8]) -> Result<Self::Value, E> {
        refuse(self.how)
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
        refuse(self.how)
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
        refuse(self.how)
    }
    fn visit_i128<E: de::Error>(self, _: i128) -> Result<Self::Value, E> {
        refuse(self.how)
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
        refuse(self.how)
    }
    fn visit_u128<E: de::Error>(self, _: u128) -> Result<Self::Value, E> {
        refuse(self.how)
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
        refuse(self.how)
    }
    fn visit_char<E: de::Error>(self, _: char) -> Result<Self::Value, E> {
        refuse(self.how)
    }
    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        refuse(self.how)
    }
    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        refuse(self.how)
    }
    fn visit_seq<A: de::SeqAccess<'de>>(self, _: A) -> Result<Self::Value, A::Error> {
        refuse(self.how)
    }
}

/// The command under the key, or the key itself: a string, or the same
/// refusal, so a value of another type isn't shown either.
struct Command {
    how: &'static str,
}

impl<'de> DeserializeSeed<'de> for Command {
    type Value = String;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<String, D::Error> {
        deserializer.deserialize_string(CommandVisitor { how: self.how })
    }
}

struct CommandVisitor {
    how: &'static str,
}

impl<'de> Visitor<'de> for CommandVisitor {
    type Value = String;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.how)
    }

    fn visit_str<E: de::Error>(self, command: &str) -> Result<String, E> {
        Ok(String::from(command))
    }
    fn visit_string<E: de::Error>(self, command: String) -> Result<String, E> {
        Ok(command)
    }
    // Every other value, including the ones serde would otherwise accept
    // as a string (`char`) or print (`i128`, `u128`), is refused.
    fn visit_bytes<E: de::Error>(self, _: &[u8]) -> Result<String, E> {
        refuse(self.how)
    }
    fn visit_char<E: de::Error>(self, _: char) -> Result<String, E> {
        refuse(self.how)
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<String, E> {
        refuse(self.how)
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<String, E> {
        refuse(self.how)
    }
    fn visit_i128<E: de::Error>(self, _: i128) -> Result<String, E> {
        refuse(self.how)
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<String, E> {
        refuse(self.how)
    }
    fn visit_u128<E: de::Error>(self, _: u128) -> Result<String, E> {
        refuse(self.how)
    }
    fn visit_unit<E: de::Error>(self) -> Result<String, E> {
        refuse(self.how)
    }
    fn visit_none<E: de::Error>(self) -> Result<String, E> {
        refuse(self.how)
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<String, E> {
        refuse(self.how)
    }
    fn visit_seq<A: de::SeqAccess<'de>>(self, _: A) -> Result<String, A::Error> {
        refuse(self.how)
    }
    fn visit_map<A: MapAccess<'de>>(self, _: A) -> Result<String, A::Error> {
        refuse(self.how)
    }
}

#[cfg(test)]
mod tests {
    //! Serde data-model values TOML never produces, given directly.
    #![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]

    use alloc::string::{String, ToString};
    use alloc::vec;

    use serde::de::value::{Error, MapDeserializer};
    use serde::de::{Deserialize, IntoDeserializer};

    use crate::{Derived, SecretRef};

    /// The message of refusing `{ <key> = value }` as a `Derived` and,
    /// under `secret`, as a `SecretRef`; neither may hold `shown`.
    fn refused<V: IntoDeserializer<'static, Error> + Clone>(value: V, shown: &str) {
        let table = |key: &'static str| {
            MapDeserializer::<_, Error>::new(vec![(key, value.clone())].into_iter())
        };
        let derived = Derived::<u8>::deserialize(table("command"))
            .unwrap_err()
            .to_string();
        assert!(derived.contains("{ command = \"<command>\" }"), "{derived}");
        assert!(!derived.contains(shown), "{derived}");
        let secret = SecretRef::deserialize(table("secret"))
            .unwrap_err()
            .to_string();
        assert!(secret.contains("{ secret = \"<command>\" }"), "{secret}");
        assert!(!secret.contains(shown), "{secret}");
    }

    #[test]
    fn a_command_of_any_other_type_is_refused_without_echoing_it() {
        refused('\u{2603}', "\u{2603}");
        refused(1_234_567_i128, "1234567");
        refused(7_654_321_u128, "7654321");
        refused(9_876_543_i64, "9876543");
        refused(true, "true");
        refused((), "()");
    }

    /// The message of refusing `{ key = "echo 1" }` as a `Derived` and as a
    /// `SecretRef`; neither may hold `shown`.
    fn key_refused<K: IntoDeserializer<'static, Error> + Clone>(key: K, shown: &str) {
        let table = || MapDeserializer::<_, Error>::new(vec![(key.clone(), "echo 1")].into_iter());
        let derived = Derived::<u8>::deserialize(table()).unwrap_err().to_string();
        assert!(derived.contains("{ command = \"<command>\" }"), "{derived}");
        assert!(!derived.contains(shown), "{derived}");
        let secret = SecretRef::deserialize(table()).unwrap_err().to_string();
        assert!(secret.contains("{ secret = \"<command>\" }"), "{secret}");
        assert!(!secret.contains(shown), "{secret}");
    }

    #[test]
    fn a_key_of_any_other_type_is_refused_without_echoing_it() {
        key_refused(1_234_567_i128, "1234567");
        key_refused(7_654_321_u128, "7654321");
        key_refused(9_876_543_i64, "9876543");
        key_refused('\u{2603}', "\u{2603}");
        key_refused(true, "true");
    }

    #[test]
    fn a_wide_integer_in_place_of_the_table_is_refused_without_echoing_it() {
        let err = Derived::<u8>::deserialize(IntoDeserializer::<Error>::into_deserializer(
            1_234_567_i128,
        ))
        .unwrap_err()
        .to_string();
        assert!(!err.contains("1234567"), "{err}");
        let ok = Derived::<u8>::deserialize(MapDeserializer::<_, Error>::new(
            vec![("command", String::from("echo 1"))].into_iter(),
        ))
        .unwrap();
        assert_eq!(ok.command(), "echo 1");
    }
}
