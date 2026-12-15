//! A `serde::Serializer` that records serde's full data model as a [`Raw`]
//! tree, so [`crate::value`] can apply the log's rules to it.

use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Display;

use serde::ser::{self, Serialize};

use crate::value::Error;

/// serde's data model, as a value was serialized: nothing is unwrapped or
/// dropped yet.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Raw {
    Unit,
    UnitStruct(&'static str),
    None,
    Some(Box<Raw>),
    Bool(bool),
    Int(i128),
    UInt(u128),
    F32(f32),
    F64(f64),
    Char(char),
    Str(String),
    Bytes(Vec<u8>),
    UnitVariant {
        name: &'static str,
        variant: &'static str,
    },
    NewtypeStruct {
        name: &'static str,
        inner: Box<Raw>,
    },
    NewtypeVariant {
        name: &'static str,
        variant: &'static str,
        inner: Box<Raw>,
    },
    /// A sequence or a tuple.
    Seq(Vec<Raw>),
    TupleStruct {
        name: &'static str,
        elems: Vec<Raw>,
    },
    TupleVariant {
        variant: &'static str,
        elems: Vec<Raw>,
    },
    Map(Vec<(Raw, Raw)>),
    Struct {
        name: &'static str,
        fields: Vec<(&'static str, Raw)>,
    },
    StructVariant {
        variant: &'static str,
        fields: Vec<(&'static str, Raw)>,
    },
}

/// Serializes `value` into a [`Raw`] tree.
pub(crate) fn to_raw<T: Serialize + ?Sized>(value: &T) -> Result<Raw, Error> {
    value.serialize(RawSerializer)
}

impl ser::Error for Error {
    fn custom<T: Display>(msg: T) -> Self {
        Error::Serialize(msg.to_string())
    }
}

struct RawSerializer;

impl ser::Serializer for RawSerializer {
    type Ok = Raw;
    type Error = Error;
    type SerializeSeq = SeqBuilder;
    type SerializeTuple = SeqBuilder;
    type SerializeTupleStruct = TupleStructBuilder;
    type SerializeTupleVariant = TupleVariantBuilder;
    type SerializeMap = MapBuilder;
    type SerializeStruct = StructBuilder;
    type SerializeStructVariant = StructVariantBuilder;

    fn serialize_bool(self, v: bool) -> Result<Raw, Error> {
        Ok(Raw::Bool(v))
    }
    fn serialize_i8(self, v: i8) -> Result<Raw, Error> {
        Ok(Raw::Int(v.into()))
    }
    fn serialize_i16(self, v: i16) -> Result<Raw, Error> {
        Ok(Raw::Int(v.into()))
    }
    fn serialize_i32(self, v: i32) -> Result<Raw, Error> {
        Ok(Raw::Int(v.into()))
    }
    fn serialize_i64(self, v: i64) -> Result<Raw, Error> {
        Ok(Raw::Int(v.into()))
    }
    fn serialize_i128(self, v: i128) -> Result<Raw, Error> {
        Ok(Raw::Int(v))
    }
    fn serialize_u8(self, v: u8) -> Result<Raw, Error> {
        Ok(Raw::UInt(v.into()))
    }
    fn serialize_u16(self, v: u16) -> Result<Raw, Error> {
        Ok(Raw::UInt(v.into()))
    }
    fn serialize_u32(self, v: u32) -> Result<Raw, Error> {
        Ok(Raw::UInt(v.into()))
    }
    fn serialize_u64(self, v: u64) -> Result<Raw, Error> {
        Ok(Raw::UInt(v.into()))
    }
    fn serialize_u128(self, v: u128) -> Result<Raw, Error> {
        Ok(Raw::UInt(v))
    }
    fn serialize_f32(self, v: f32) -> Result<Raw, Error> {
        Ok(Raw::F32(v))
    }
    fn serialize_f64(self, v: f64) -> Result<Raw, Error> {
        Ok(Raw::F64(v))
    }
    fn serialize_char(self, v: char) -> Result<Raw, Error> {
        Ok(Raw::Char(v))
    }
    fn serialize_str(self, v: &str) -> Result<Raw, Error> {
        Ok(Raw::Str(v.into()))
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<Raw, Error> {
        Ok(Raw::Bytes(v.into()))
    }
    fn serialize_none(self) -> Result<Raw, Error> {
        Ok(Raw::None)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Raw, Error> {
        Ok(Raw::Some(Box::new(to_raw(value)?)))
    }
    fn serialize_unit(self) -> Result<Raw, Error> {
        Ok(Raw::Unit)
    }
    fn serialize_unit_struct(self, name: &'static str) -> Result<Raw, Error> {
        Ok(Raw::UnitStruct(name))
    }
    fn serialize_unit_variant(
        self,
        name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<Raw, Error> {
        Ok(Raw::UnitVariant { name, variant })
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<Raw, Error> {
        Ok(Raw::NewtypeStruct {
            name,
            inner: Box::new(to_raw(value)?),
        })
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Raw, Error> {
        Ok(Raw::NewtypeVariant {
            name,
            variant,
            inner: Box::new(to_raw(value)?),
        })
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<SeqBuilder, Error> {
        Ok(SeqBuilder(Vec::with_capacity(len.unwrap_or(0))))
    }
    fn serialize_tuple(self, len: usize) -> Result<SeqBuilder, Error> {
        Ok(SeqBuilder(Vec::with_capacity(len)))
    }
    fn serialize_tuple_struct(
        self,
        name: &'static str,
        len: usize,
    ) -> Result<TupleStructBuilder, Error> {
        Ok(TupleStructBuilder {
            name,
            elems: Vec::with_capacity(len),
        })
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<TupleVariantBuilder, Error> {
        Ok(TupleVariantBuilder {
            variant,
            elems: Vec::with_capacity(len),
        })
    }
    fn serialize_map(self, len: Option<usize>) -> Result<MapBuilder, Error> {
        Ok(MapBuilder {
            entries: Vec::with_capacity(len.unwrap_or(0)),
            key: None,
        })
    }
    fn serialize_struct(self, name: &'static str, len: usize) -> Result<StructBuilder, Error> {
        Ok(StructBuilder {
            name,
            fields: Vec::with_capacity(len),
        })
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<StructVariantBuilder, Error> {
        Ok(StructVariantBuilder {
            variant,
            fields: Vec::with_capacity(len),
        })
    }
}

pub(crate) struct SeqBuilder(Vec<Raw>);

impl ser::SerializeSeq for SeqBuilder {
    type Ok = Raw;
    type Error = Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.0.push(to_raw(value)?);
        Ok(())
    }
    fn end(self) -> Result<Raw, Error> {
        Ok(Raw::Seq(self.0))
    }
}

impl ser::SerializeTuple for SeqBuilder {
    type Ok = Raw;
    type Error = Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        ser::SerializeSeq::serialize_element(self, value)
    }
    fn end(self) -> Result<Raw, Error> {
        ser::SerializeSeq::end(self)
    }
}

pub(crate) struct TupleStructBuilder {
    name: &'static str,
    elems: Vec<Raw>,
}

impl ser::SerializeTupleStruct for TupleStructBuilder {
    type Ok = Raw;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.elems.push(to_raw(value)?);
        Ok(())
    }
    fn end(self) -> Result<Raw, Error> {
        Ok(Raw::TupleStruct {
            name: self.name,
            elems: self.elems,
        })
    }
}

pub(crate) struct TupleVariantBuilder {
    variant: &'static str,
    elems: Vec<Raw>,
}

impl ser::SerializeTupleVariant for TupleVariantBuilder {
    type Ok = Raw;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.elems.push(to_raw(value)?);
        Ok(())
    }
    fn end(self) -> Result<Raw, Error> {
        Ok(Raw::TupleVariant {
            variant: self.variant,
            elems: self.elems,
        })
    }
}

pub(crate) struct MapBuilder {
    entries: Vec<(Raw, Raw)>,
    key: Option<Raw>,
}

impl ser::SerializeMap for MapBuilder {
    type Ok = Raw;
    type Error = Error;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        self.key = Some(to_raw(key)?);
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let key = self
            .key
            .take()
            .ok_or_else(|| Error::Serialize("a map value was given before its key".into()))?;
        self.entries.push((key, to_raw(value)?));
        Ok(())
    }
    fn end(self) -> Result<Raw, Error> {
        Ok(Raw::Map(self.entries))
    }
}

pub(crate) struct StructBuilder {
    name: &'static str,
    fields: Vec<(&'static str, Raw)>,
}

impl ser::SerializeStruct for StructBuilder {
    type Ok = Raw;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.fields.push((key, to_raw(value)?));
        Ok(())
    }
    fn end(self) -> Result<Raw, Error> {
        Ok(Raw::Struct {
            name: self.name,
            fields: self.fields,
        })
    }
}

pub(crate) struct StructVariantBuilder {
    variant: &'static str,
    fields: Vec<(&'static str, Raw)>,
}

impl ser::SerializeStructVariant for StructVariantBuilder {
    type Ok = Raw;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.fields.push((key, to_raw(value)?));
        Ok(())
    }
    fn end(self) -> Result<Raw, Error> {
        Ok(Raw::StructVariant {
            variant: self.variant,
            fields: self.fields,
        })
    }
}
