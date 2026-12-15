//! Property tests: no rendered JSON object has two members with the same
//! name, and no text line repeats a payload path, whatever mix of key
//! types a serialized map holds; and a key renders the same as its
//! string form.

#![allow(clippy::expect_used, clippy::panic, reason = "tests")]
#![allow(
    clippy::std_instead_of_alloc,
    clippy::std_instead_of_core,
    reason = "tests"
)]

use std::collections::BTreeSet;
use std::fmt;

use ganzir_log::{Error, Format, Head, Kind, Level, Payload, render};
use proptest::prelude::*;
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Serialize, Serializer};

/// A map key of one of the supported types.
#[derive(Debug, Clone)]
enum MapKey {
    Str(String),
    Int(i8),
    UInt(u8),
    Bool(bool),
    Char(char),
}

impl MapKey {
    /// The name the key should render as.
    fn name(&self) -> String {
        match self {
            MapKey::Str(s) => s.clone(),
            MapKey::Int(n) => n.to_string(),
            MapKey::UInt(n) => n.to_string(),
            MapKey::Bool(b) => b.to_string(),
            MapKey::Char(c) => c.to_string(),
        }
    }
}

impl Serialize for MapKey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            MapKey::Str(v) => s.serialize_str(v),
            MapKey::Int(v) => s.serialize_i8(*v),
            MapKey::UInt(v) => s.serialize_u8(*v),
            MapKey::Bool(v) => s.serialize_bool(*v),
            MapKey::Char(v) => s.serialize_char(*v),
        }
    }
}

/// A value whose maps hold their entries in order, repeats included.
#[derive(Debug, Clone)]
enum Tree {
    Leaf(u8),
    List(Vec<Tree>),
    Map(Vec<(MapKey, Tree)>),
}

impl Tree {
    /// Whether two keys of one map anywhere in the tree share a name.
    fn collides(&self) -> bool {
        match self {
            Tree::Leaf(_) => false,
            Tree::List(items) => items.iter().any(Tree::collides),
            Tree::Map(entries) => {
                let mut names = BTreeSet::new();
                entries.iter().any(|(k, _)| !names.insert(k.name()))
                    || entries.iter().any(|(_, v)| v.collides())
            }
        }
    }
}

impl Tree {
    /// The same tree with every map key replaced by its string form.
    fn with_string_keys(&self) -> Tree {
        match self {
            Tree::Leaf(n) => Tree::Leaf(*n),
            Tree::List(items) => Tree::List(items.iter().map(Tree::with_string_keys).collect()),
            Tree::Map(entries) => Tree::Map(
                entries
                    .iter()
                    .map(|(k, v)| (MapKey::Str(k.name()), v.with_string_keys()))
                    .collect(),
            ),
        }
    }
}

impl Serialize for Tree {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Tree::Leaf(n) => s.serialize_u8(*n),
            Tree::List(items) => s.collect_seq(items),
            Tree::Map(entries) => s.collect_map(entries.iter().map(|(k, v)| (k, v))),
        }
    }
}

/// Keys drawn from a small pool, so different types often share a name.
fn map_key() -> impl Strategy<Value = MapKey> {
    prop_oneof![
        prop::sample::select(vec!["1", "2", "true", "false", "a", "-1"])
            .prop_map(|s| MapKey::Str(s.into())),
        (-1i8..3).prop_map(MapKey::Int),
        (0u8..3).prop_map(MapKey::UInt),
        any::<bool>().prop_map(MapKey::Bool),
        prop::sample::select(vec!['1', 'a']).prop_map(MapKey::Char),
    ]
}

fn tree() -> impl Strategy<Value = Tree> {
    any::<u8>()
        .prop_map(Tree::Leaf)
        .prop_recursive(3, 24, 4, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..3).prop_map(Tree::List),
                prop::collection::vec((map_key(), inner), 0..4).prop_map(Tree::Map),
            ]
        })
}

/// Deserializes any JSON value, failing on an object with a repeated
/// member name, which `serde_json::Value` would silently collapse.
#[derive(Debug)]
struct NoRepeats;

impl<'de> Deserialize<'de> for NoRepeats {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(NoRepeats)
    }
}

impl<'de> Visitor<'de> for NoRepeats {
    type Value = NoRepeats;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(NoRepeats)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(NoRepeats)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(NoRepeats)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(NoRepeats)
    }
    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(NoRepeats)
    }
    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(NoRepeats)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
        while seq.next_element::<NoRepeats>()?.is_some() {}
        Ok(NoRepeats)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self, A::Error> {
        let mut names = BTreeSet::new();
        while let Some(name) = map.next_key::<String>()? {
            if !names.insert(name.clone()) {
                return Err(de::Error::custom(format!("repeated member {name:?}")));
            }
            map.next_value::<NoRepeats>()?;
        }
        Ok(NoRepeats)
    }
}

proptest! {
    #[test]
    fn no_rendered_object_repeats_a_member_name(tree in tree()) {
        let head = Head::new(0, Level::Info, Kind::Fact);
        match Payload::from_serialize(&tree) {
            Ok(payload) => {
                prop_assert!(!tree.collides(), "accepted a map with colliding keys: {tree:?}");
                let line = render(Format::Json, &head, &payload, None).line;
                let parsed = serde_json::from_str::<NoRepeats>(&line);
                prop_assert!(parsed.is_ok(), "{parsed:?} in {line}");
                let text = render(Format::Text, &head, &payload, None).line;
                let repeated = repeated_path(&text);
                prop_assert!(repeated.is_none(), "{repeated:?} repeats in {text}");
            }
            Err(err) => {
                prop_assert!(matches!(err, Error::DuplicateField(_)), "{err:?}");
                prop_assert!(tree.collides(), "rejected {tree:?} with {err:?}");
            }
        }
    }
}

proptest! {
    #[test]
    fn a_key_renders_as_its_string_form(tree in tree()) {
        let head = Head::new(0, Level::Info, Kind::Fact);
        let named = tree.with_string_keys();
        match (Payload::from_serialize(&tree), Payload::from_serialize(&named)) {
            (Ok(payload), Ok(twin)) => {
                for format in [Format::Text, Format::Json] {
                    prop_assert_eq!(
                        render(format, &head, &payload, None).line,
                        render(format, &head, &twin, None).line
                    );
                }
            }
            (Err(err), Err(twin)) => prop_assert_eq!(err, twin),
            (left, right) => prop_assert!(false, "{left:?} but {right:?}"),
        }
    }
}

/// The first payload path a text line repeats.
///
/// The generated keys and values hold no spaces and no `=`, so the tail
/// after the eight head fields splits into `path=value` pairs on spaces.
fn repeated_path(line: &str) -> Option<String> {
    let mut paths = BTreeSet::new();
    line.split(' ')
        .skip(8)
        .filter_map(|pair| pair.split_once('=').map(|(path, _)| path.to_owned()))
        .find(|path| !paths.insert(path.clone()))
}

/// The negative control: the text check catches a repeated path.
#[test]
fn the_text_check_catches_a_repeated_path() {
    let head = "1970-01-01T00:00:00.000Z I - - - • - -";
    assert_eq!(
        repeated_path(&format!("{head} m.1=1 m.\"1\"=2 m.1=3")),
        Some("m.1".into())
    );
    assert_eq!(repeated_path(&format!("{head} m.1=1 m.\"1\"=2")), None);
}

/// The negative control: the check catches a repeated member name.
#[test]
fn the_check_catches_a_repeated_member() {
    assert!(serde_json::from_str::<NoRepeats>(r#"{"a":[{"1":1,"1":2}]}"#).is_err());
    assert!(serde_json::from_str::<NoRepeats>(r#"{"a":[{"1":1,"2":2}]}"#).is_ok());
}
