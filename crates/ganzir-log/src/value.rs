//! The log's own tree, and how a serialized value becomes one.

use alloc::borrow::Cow;
use alloc::collections::BTreeMap;
use alloc::collections::btree_map::Entry;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use ganzir::REPLY_TOKEN;
use ganzir_run::InstanceId;
use serde::Serialize;

use crate::ser::{Raw, to_raw};
use crate::{Format, Head, LOG_FORMAT, PluginRef, roster_line, run_line};

/// Represents a field, list item or scalar in a log payload.
///
/// Build these values directly for adapter fields or obtain them through
/// [`Payload::from_serialize`]. List elements keep their order; map
/// fields render in their names' lexical order.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `None` or `()`. Left out as a map's value; in a list, written `-` in
    /// text and `null` in JSON, so the other elements keep their indices.
    None,
    /// A boolean rendered as the literal `true` or `false`.
    Bool(bool),
    /// A signed number rendered in decimal, including its sign when negative.
    Int(i128),
    /// An unsigned number rendered in decimal across the full `u128` range.
    UInt(u128),
    /// A single-precision number, rendered in round-trip decimal form when finite.
    F32(f32),
    /// A double-precision number, rendered in round-trip decimal form when finite.
    F64(f64),
    /// A string, a `char`, or a unit variant's name.
    Str(String),
    /// Formatted field text, quoted in text output unless replaced by a digest.
    Quoted(String),
    /// A [`Reply`](ganzir::Reply)'s Request number.
    ///
    /// A lone Reply is removed from the payload fields when the record uses
    /// it as the RID or the head supplies the same RID. In a list its
    /// position is retained with the format's missing-value marker.
    Reply(u64),
    /// A sequence, a tuple, or bytes.
    List(Vec<Value>),
    /// A struct's fields, a map's entries, or one data variant (its name as
    /// the only key).
    ///
    /// Each name identifies one value, so no rendered object repeats a
    /// member and no text path from the payload repeats. Both outputs write
    /// the fields in the names' lexical order.
    Map(BTreeMap<String, Value>),
}

/// Selects how a payload name appears in a log record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Name {
    /// No variant or struct name was reached: `-` in text, left out of
    /// JSON.
    None,
    /// A serialized variant or struct name.
    ///
    /// Text uses a bare name when it can be read unambiguously and quotes
    /// it otherwise.
    Ident(Cow<'static, str>),
    /// An adapter message or startup record name, always quoted in text.
    Text(String),
}

/// Holds a record's name and data fields for [`render`](crate::render).
#[derive(Debug, Clone, PartialEq)]
pub struct Payload {
    name: Name,
    body: Value,
    startup: Option<Startup>,
}

#[derive(Debug, Clone, PartialEq)]
enum Startup {
    Run,
    Roster(Vec<(usize, String)>),
}

impl Payload {
    /// Extracts a record name and body from a serializable Message, Command or other value.
    ///
    /// The name is the last variant reached through newtype variants,
    /// newtype structs and `Some`, or the last struct name if no variant
    /// was reached. Descent stops at a [`Reply`](ganzir::Reply) or at a
    /// newtype variant named `Ok` or `Err` of an enum named `Result`.
    /// For that enum shape, `Ok` is transparent in the body and `Err`
    /// becomes a map entry named `err`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_log::{Name, Payload};
    ///
    /// #[derive(serde::Serialize)]
    /// struct Started { workers: u8 }
    ///
    /// let payload = Payload::from_serialize(&Started { workers: 2 })?;
    /// assert_eq!(payload.name(), &Name::Ident("Started".into()));
    /// # Ok::<(), ganzir_log::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`Error::Serialize`] for a serializer failure,
    /// [`Error::MapKey`] for a map key of an unsupported type,
    /// [`Error::DuplicateField`] when two keys of one map or two fields of
    /// one struct have the same name, such as the integer `1` and the
    /// string `"1"`, or [`Error::Reply`] for a malformed encoded Reply.
    ///
    /// # Panics
    ///
    /// Propagates a panic from the supplied [`Serialize`] implementation.
    ///
    /// # Abort
    ///
    /// Sufficiently deep nesting can exhaust the thread's stack.
    pub fn from_serialize<T: Serialize + ?Sized>(value: &T) -> Result<Self, Error> {
        let raw = to_raw(value)?;
        descend(&raw)
    }

    /// Builds a payload from an adapter's message text and named fields.
    ///
    /// The name is [`Name::Text`] and the fields form a [`Value::Map`],
    /// which renders them in their names' lexical order.
    /// See [`crate::render`] for an example that builds and renders an
    /// adapter line.
    ///
    /// # Panics
    ///
    /// Propagates a panic from the supplied message text's conversion.
    pub fn adapter_line(message: impl Into<String>, fields: BTreeMap<String, Value>) -> Self {
        Self::new(Name::Text(message.into()), Value::Map(fields))
    }

    /// Pairs an explicit record name with its body for direct rendering.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_log::{Name, Payload, Value};
    ///
    /// let payload = Payload::new(Name::Ident("Ready".into()), Value::None);
    /// assert_eq!(payload.body(), &Value::None);
    /// ```
    pub fn new(name: Name, body: Value) -> Self {
        Self {
            name,
            body,
            startup: None,
        }
    }

    pub(crate) fn run(instance: InstanceId) -> Self {
        Self {
            startup: Some(Startup::Run),
            ..Self::adapter_line(
                "run",
                BTreeMap::from([
                    ("instance".into(), Value::Str(instance.to_string())),
                    ("log-format".into(), Value::UInt(LOG_FORMAT.into())),
                ]),
            )
        }
    }

    pub(crate) fn roster(plugins: Vec<(usize, String)>) -> Self {
        let labels = plugins
            .iter()
            .map(|(id, name)| Value::Str(alloc::format!("{id}:{name}")))
            .collect();
        Self {
            startup: Some(Startup::Roster(plugins)),
            ..Self::adapter_line(
                "roster",
                BTreeMap::from([("plugins".into(), Value::List(labels))]),
            )
        }
    }

    pub(crate) fn startup_line(&self, format: Format, head: &Head<'_>) -> Option<String> {
        let instance = head.instance?;
        match self.startup.as_ref()? {
            Startup::Run => Some(run_line(format, head.time_ms, instance)),
            Startup::Roster(plugins) => {
                let labels: Vec<_> = plugins
                    .iter()
                    .map(|(order, name)| PluginRef {
                        order: *order,
                        name,
                    })
                    .collect();
                Some(roster_line(format, head.time_ms, instance, &labels))
            }
        }
    }

    /// The payload's NAME.
    pub fn name(&self) -> &Name {
        &self.name
    }

    /// Returns the body used to render the record's payload fields.
    ///
    /// A [`Value::Map`]'s entries become fields. Other rendered values use
    /// the field name `value`. [`Value::None`] and a Reply promoted to the
    /// head contribute no field at the top level.
    pub fn body(&self) -> &Value {
        &self.body
    }
}

/// Why a payload could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The value's `Serialize` impl failed, with its message.
    Serialize(String),
    /// A map key cannot be represented as a path segment.
    ///
    /// Supported keys are strings, integers, bools, chars, unit variants,
    /// and Reply numbers. Newtypes and `Some` can wrap a supported key.
    MapKey,
    /// An encoded [`Reply`](ganzir::Reply) held a value other than an integer fitting in `u64`.
    Reply,
    /// One object would hold two fields with this name.
    ///
    /// Two keys of one map, or two fields of one struct, have the same
    /// name, such as the integer key `1` and the string key `"1"`, or a
    /// struct field and another made the same by `#[serde(rename)]` or
    /// `#[serde(flatten)]`.
    DuplicateField(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Serialize(msg) => write!(f, "the value failed to serialize: {msg}"),
            Error::MapKey => {
                f.write_str("a map key is not a string, integer, bool or unit variant")
            }
            Error::Reply => f.write_str("a Reply does not hold a Request number"),
            Error::DuplicateField(name) => {
                f.write_str("two fields of one object have the same name ")?;
                let mut quoted = String::new();
                crate::scalar::json_str(&mut quoted, name);
                f.write_str(&quoted)
            }
        }
    }
}

impl core::error::Error for Error {}

fn is_result(name: &str, variant: &str) -> bool {
    name == "Result" && (variant == "Ok" || variant == "Err")
}

fn descend(raw: &Raw) -> Result<Payload, Error> {
    let mut variant: Option<&'static str> = None;
    let mut strukt: Option<&'static str> = None;
    let mut node = raw;
    let body = loop {
        match node {
            Raw::NewtypeVariant {
                name,
                variant: v,
                inner,
            } if !is_result(name, v) => {
                variant = Some(v);
                node = inner;
            }
            Raw::NewtypeStruct { name, inner } if *name != REPLY_TOKEN => {
                strukt = Some(name);
                node = inner;
            }
            Raw::Some(inner) => node = inner,
            Raw::UnitVariant { variant: v, .. } => {
                variant = Some(v);
                break Value::None;
            }
            Raw::StructVariant { variant: v, fields } => {
                variant = Some(v);
                break fields_value(fields)?;
            }
            Raw::TupleVariant { variant: v, elems } => {
                variant = Some(v);
                break list(elems)?;
            }
            Raw::Struct { name, fields } => {
                strukt = Some(name);
                break fields_value(fields)?;
            }
            Raw::UnitStruct(name) => {
                strukt = Some(name);
                break Value::None;
            }
            Raw::TupleStruct { name, elems } => {
                strukt = Some(name);
                break list(elems)?;
            }
            other => break normalize(other)?,
        }
    };
    let name = match variant.or(strukt) {
        Some(name) => Name::Ident(Cow::Borrowed(name)),
        None => Name::None,
    };
    Ok(Payload::new(name, body))
}

fn normalize(raw: &Raw) -> Result<Value, Error> {
    Ok(match raw {
        Raw::Unit | Raw::UnitStruct(_) | Raw::None => Value::None,
        Raw::Some(inner) => normalize(inner)?,
        Raw::Bool(b) => Value::Bool(*b),
        Raw::Int(n) => Value::Int(*n),
        Raw::UInt(n) => Value::UInt(*n),
        Raw::F32(x) => Value::F32(*x),
        Raw::F64(x) => Value::F64(*x),
        Raw::Char(c) => Value::Str(c.to_string()),
        Raw::Str(s) => Value::Str(s.clone()),
        Raw::Bytes(bytes) => Value::List(bytes.iter().map(|b| Value::UInt((*b).into())).collect()),
        Raw::UnitVariant { variant, .. } => Value::Str((*variant).into()),
        Raw::NewtypeStruct { name, inner } if *name == REPLY_TOKEN => Value::Reply(reply(inner)?),
        Raw::NewtypeStruct { inner, .. } => normalize(inner)?,
        Raw::NewtypeVariant {
            name,
            variant,
            inner,
        } => match (is_result(name, variant), *variant) {
            (true, "Ok") => normalize(inner)?,
            (true, _) => {
                let err = match normalize(inner)? {
                    Value::None => Value::Map(BTreeMap::new()),
                    err => err,
                };
                one("err", err)
            }
            (false, _) => match normalize(inner)? {
                Value::None => Value::Str((*variant).into()),
                value => one(variant, value),
            },
        },
        Raw::Seq(elems) | Raw::TupleStruct { elems, .. } => list(elems)?,
        Raw::TupleVariant { variant, elems } => one(variant, list(elems)?),
        Raw::Map(entries) => {
            let mut map = BTreeMap::new();
            for (key, value) in entries {
                add_field(&mut map, map_key(key)?, value)?;
            }
            without_none(map)
        }
        Raw::Struct { fields, .. } => fields_value(fields)?,
        Raw::StructVariant { variant, fields } => one(variant, fields_value(fields)?),
    })
}

fn list(elems: &[Raw]) -> Result<Value, Error> {
    elems
        .iter()
        .map(normalize)
        .collect::<Result<_, _>>()
        .map(Value::List)
}

fn fields_value(fields: &[(&'static str, Raw)]) -> Result<Value, Error> {
    let mut map = BTreeMap::new();
    for (key, value) in fields {
        add_field(&mut map, (*key).into(), value)?;
    }
    Ok(without_none(map))
}

/// A map of one field.
fn one(name: &str, value: Value) -> Value {
    Value::Map(BTreeMap::from([(name.into(), value)]))
}

/// Adds a field, refusing a name the object already has.
///
/// The name is checked before the value is normalized, so a repeat is
/// reported ahead of any error inside the value. `None` values are kept
/// here, so a name they repeat is still refused; [`without_none`] drops
/// them once every name is in.
fn add_field(map: &mut BTreeMap<String, Value>, name: String, raw: &Raw) -> Result<(), Error> {
    match map.entry(name) {
        Entry::Occupied(entry) => Err(Error::DuplicateField(entry.key().clone())),
        Entry::Vacant(entry) => {
            entry.insert(normalize(raw)?);
            Ok(())
        }
    }
}

/// The map without its `None` fields, which neither output writes.
fn without_none(mut map: BTreeMap<String, Value>) -> Value {
    map.retain(|_, value| !matches!(value, Value::None));
    Value::Map(map)
}

fn reply(inner: &Raw) -> Result<u64, Error> {
    match inner {
        Raw::UInt(n) => u64::try_from(*n).map_err(|_| Error::Reply),
        Raw::Int(n) => u64::try_from(*n).map_err(|_| Error::Reply),
        _ => Err(Error::Reply),
    }
}

/// Converts a serialized map key to its name, as `serde_json` does: a
/// string, `char` or unit variant is itself, a bool is `true` or `false`,
/// and an integer or a `Reply` is its decimal form.
fn map_key(raw: &Raw) -> Result<String, Error> {
    match raw {
        Raw::Str(s) => Ok(s.clone()),
        Raw::Char(c) => Ok(c.to_string()),
        Raw::Bool(b) => Ok(b.to_string()),
        Raw::Int(n) => Ok(n.to_string()),
        Raw::UInt(n) => Ok(n.to_string()),
        Raw::UnitVariant { variant, .. } => Ok((*variant).into()),
        Raw::NewtypeStruct { name, inner } if *name == REPLY_TOKEN => {
            reply(inner).map(|n| n.to_string())
        }
        Raw::NewtypeStruct { inner, .. } | Raw::Some(inner) => map_key(inner),
        _ => Err(Error::MapKey),
    }
}

/// How many `Reply`s `value` holds, and the first one's number.
pub(crate) fn replies(value: &Value) -> (usize, Option<u64>) {
    match value {
        Value::Reply(n) => (1, Some(*n)),
        Value::List(items) => items
            .iter()
            .fold((0, None), |acc, item| add(acc, replies(item))),
        Value::Map(entries) => entries
            .iter()
            .fold((0, None), |acc, (_, item)| add(acc, replies(item))),
        _ => (0, None),
    }
}

fn add(a: (usize, Option<u64>), b: (usize, Option<u64>)) -> (usize, Option<u64>) {
    (a.0.saturating_add(b.0), a.1.or(b.1))
}

/// The line's RID, and whether the payload's one `Reply` leaves the tail.
///
/// The head's RID wins. A single `Reply` becomes the RID when the head has
/// none, and leaves the tail when it is the RID. With several, RID is the
/// head's or `-`, and each stays in the tail.
pub(crate) fn rid_rule(head: Option<u64>, body: &Value) -> (Option<u64>, bool) {
    match (head, replies(body)) {
        (Some(rid), (1, Some(reply))) => (Some(rid), rid == reply),
        (Some(rid), _) => (Some(rid), false),
        (None, (1, Some(reply))) => (Some(reply), true),
        (None, _) => (None, false),
    }
}
