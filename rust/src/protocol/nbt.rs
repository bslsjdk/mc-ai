//! Lossless Minecraft network NBT for Java Edition 1.20.5+.
//!
//! The wire root is anonymous: one tag type byte followed by its payload.
//! Optional roots add a presence byte. NBT types are retained in NbtValue,
//! including numeric widths, typed arrays and empty-list element types.
//!
//! Codec integration uses a tagged JSON representation for values whose NBT
//! type cannot be inferred from plain JSON. A compound that collides with the
//! reserved marker key is escaped as a tagged compound.

use std::collections::BTreeMap;

use serde_json::{Map, Value};
use thiserror::Error;

use super::{ProtocolError, Reader, Writer};

const TAG_END: u8 = 0;
const TAG_BYTE: u8 = 1;
const TAG_SHORT: u8 = 2;
const TAG_INT: u8 = 3;
const TAG_LONG: u8 = 4;
const TAG_FLOAT: u8 = 5;
const TAG_DOUBLE: u8 = 6;
const TAG_BYTE_ARRAY: u8 = 7;
const TAG_STRING: u8 = 8;
const TAG_LIST: u8 = 9;
const TAG_COMPOUND: u8 = 10;
const TAG_INT_ARRAY: u8 = 11;
const TAG_LONG_ARRAY: u8 = 12;

const MAX_NBT_BYTES: usize = 2 * 1024 * 1024;
const MAX_DEPTH: usize = 512;
const MAX_COLLECTION_ITEMS: usize = 1_000_000;
const MARKER: &str = "$mcai_nbt";

/// Invalid, truncated, or excessive NBT data.
#[derive(Debug, Error)]
pub enum NbtError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error("unknown NBT tag type {0}")]
    UnknownTag(u8),
    #[error("negative NBT collection length {0}")]
    NegativeLength(i32),
    #[error("NBT collection length {actual} exceeds limit {limit}")]
    CollectionTooLarge { actual: usize, limit: usize },
    #[error("non-empty NBT list cannot have TAG_End elements")]
    EndElementList,
    #[error("NBT nesting exceeds the maximum depth of 512")]
    NestingLimit,
    #[error("NBT payload exceeds the vanilla 2 MiB network size limit")]
    SizeLimit,
    #[error("NBT string exceeds the 65535-byte wire limit")]
    StringTooLong,
    #[error("invalid or unsupported modified UTF-8 in NBT string")]
    InvalidModifiedUtf8,
    #[error("unsupported JSON value for NBT: {0}")]
    UnsupportedValue(String),
    #[error("NBT list contains values with incompatible tag types")]
    HeterogeneousList,
    #[error("NBT numeric value is outside the supported signed range")]
    IntegerOutOfRange,
    #[error("invalid tagged NBT JSON value: {0}")]
    InvalidTaggedValue(String),
}

/// Lossless NBT value tree.
#[derive(Debug, Clone, PartialEq)]
pub enum NbtValue {
    End,
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    List {
        element_type: u8,
        values: Vec<NbtValue>,
    },
    Compound(BTreeMap<String, NbtValue>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl NbtValue {
    pub const fn tag_id(&self) -> u8 {
        match self {
            Self::End => TAG_END,
            Self::Byte(_) => TAG_BYTE,
            Self::Short(_) => TAG_SHORT,
            Self::Int(_) => TAG_INT,
            Self::Long(_) => TAG_LONG,
            Self::Float(_) => TAG_FLOAT,
            Self::Double(_) => TAG_DOUBLE,
            Self::ByteArray(_) => TAG_BYTE_ARRAY,
            Self::String(_) => TAG_STRING,
            Self::List { .. } => TAG_LIST,
            Self::Compound(_) => TAG_COMPOUND,
            Self::IntArray(_) => TAG_INT_ARRAY,
            Self::LongArray(_) => TAG_LONG_ARRAY,
        }
    }

    /// Convert to JSON without losing NBT tag identity.
    ///
    /// Compounds are ordinary JSON objects unless they contain the reserved
    /// marker key. Typed scalars, typed arrays, and lists use marker objects.
    pub fn to_json_value(&self) -> Value {
        match self {
            Self::End => Value::Null,
            Self::Byte(value) => tagged("byte", Value::from(*value)),
            Self::Short(value) => tagged("short", Value::from(*value)),
            Self::Int(value) => tagged("int", Value::from(*value)),
            Self::Long(value) => tagged("long", Value::from(*value)),
            Self::Float(value) => tagged("float_bits", Value::from(value.to_bits())),
            Self::Double(value) => tagged("double_bits", Value::from(value.to_bits())),
            Self::ByteArray(values) => tagged(
                "byte_array",
                Value::Array(values.iter().map(|value| Value::from(*value)).collect()),
            ),
            Self::String(value) => Value::String(value.clone()),
            Self::List {
                element_type,
                values,
            } => {
                let mut fields = Map::with_capacity(2);
                fields.insert("element_type".into(), Value::from(*element_type));
                fields.insert(
                    "values".into(),
                    Value::Array(values.iter().map(Self::to_json_value).collect()),
                );
                tagged("list", Value::Object(fields))
            }
            Self::Compound(values) => {
                let mut object = Map::with_capacity(values.len());
                for (name, value) in values {
                    object.insert(name.clone(), value.to_json_value());
                }
                if object.contains_key(MARKER) {
                    tagged("compound", Value::Object(object))
                } else {
                    Value::Object(object)
                }
            }
            Self::IntArray(values) => tagged(
                "int_array",
                Value::Array(values.iter().map(|value| Value::from(*value)).collect()),
            ),
            Self::LongArray(values) => tagged(
                "long_array",
                Value::Array(values.iter().map(|value| Value::from(*value)).collect()),
            ),
        }
    }

    /// Parse the tagged JSON form emitted by to_json_value. Plain JSON values
    /// are accepted as a convenience for agent-generated NBT compounds.
    pub fn from_json_value(value: &Value) -> Result<Self, NbtError> {
        if let Some(tag) = marker_payload(value) {
            return Self::from_tagged_json(tag);
        }

        match value {
            Value::Null => Ok(Self::End),
            Value::Bool(value) => Ok(Self::Byte(if *value { 1 } else { 0 })),
            Value::Number(number) => {
                if let Some(value) = number.as_i64() {
                    if let Ok(value) = i32::try_from(value) {
                        Ok(Self::Int(value))
                    } else {
                        Ok(Self::Long(value))
                    }
                } else if number.as_u64().is_some() {
                    Err(NbtError::IntegerOutOfRange)
                } else {
                    number
                        .as_f64()
                        .map(Self::Double)
                        .ok_or_else(|| NbtError::UnsupportedValue(value.to_string()))
                }
            }
            Value::String(value) => Ok(Self::String(value.clone())),
            Value::Array(values) => {
                check_collection(values.len())?;
                let parsed: Vec<Self> = values
                    .iter()
                    .map(Self::from_json_value)
                    .collect::<Result<_, _>>()?;
                let element_type = parsed.first().map_or(TAG_END, Self::tag_id);
                if parsed.iter().any(|item| item.tag_id() != element_type) {
                    return Err(NbtError::HeterogeneousList);
                }
                Ok(Self::List {
                    element_type,
                    values: parsed,
                })
            }
            Value::Object(values) => {
                let mut compound = BTreeMap::new();
                for (name, value) in values {
                    compound.insert(name.clone(), Self::from_json_value(value)?);
                }
                Ok(Self::Compound(compound))
            }
        }
    }

    fn from_tagged_json(tag: &Value) -> Result<Self, NbtError> {
        let object = tag
            .as_object()
            .ok_or_else(|| NbtError::InvalidTaggedValue(tag.to_string()))?;
        let kind = object
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| NbtError::InvalidTaggedValue(tag.to_string()))?;
        let value = object
            .get("value")
            .ok_or_else(|| NbtError::InvalidTaggedValue(tag.to_string()))?;

        match kind {
            "compound" => {
                let object = value
                    .as_object()
                    .ok_or_else(|| NbtError::InvalidTaggedValue(value.to_string()))?;
                let mut compound = BTreeMap::new();
                for (name, child) in object {
                    compound.insert(name.clone(), Self::from_json_value(child)?);
                }
                Ok(Self::Compound(compound))
            }
            "byte" => Ok(Self::Byte(
                value_i64(value)?
                    .try_into()
                    .map_err(|_| NbtError::IntegerOutOfRange)?,
            )),
            "short" => Ok(Self::Short(
                value_i64(value)?
                    .try_into()
                    .map_err(|_| NbtError::IntegerOutOfRange)?,
            )),
            "int" => Ok(Self::Int(
                value_i64(value)?
                    .try_into()
                    .map_err(|_| NbtError::IntegerOutOfRange)?,
            )),
            "long" => Ok(Self::Long(value_i64(value)?)),
            "float_bits" => {
                let bits: u32 = value_u64(value)?
                    .try_into()
                    .map_err(|_| NbtError::IntegerOutOfRange)?;
                Ok(Self::Float(f32::from_bits(bits)))
            }
            "double_bits" => Ok(Self::Double(f64::from_bits(value_u64(value)?))),
            "byte_array" => {
                let values = value_array(value)?;
                check_collection(values.len())?;
                let values = values
                    .iter()
                    .map(|value| {
                        value_i64(value)?
                            .try_into()
                            .map_err(|_| NbtError::IntegerOutOfRange)
                    })
                    .collect::<Result<_, _>>()?;
                Ok(Self::ByteArray(values))
            }
            "int_array" => {
                let values = value_array(value)?;
                check_collection(values.len())?;
                let values = values
                    .iter()
                    .map(|value| {
                        value_i64(value)?
                            .try_into()
                            .map_err(|_| NbtError::IntegerOutOfRange)
                    })
                    .collect::<Result<_, _>>()?;
                Ok(Self::IntArray(values))
            }
            "long_array" => {
                let values = value_array(value)?;
                check_collection(values.len())?;
                let values = values.iter().map(value_i64).collect::<Result<_, _>>()?;
                Ok(Self::LongArray(values))
            }
            "list" => {
                let fields = value
                    .as_object()
                    .ok_or_else(|| NbtError::InvalidTaggedValue(value.to_string()))?;
                let element_type: u8 = fields
                    .get("element_type")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| NbtError::InvalidTaggedValue(value.to_string()))?
                    .try_into()
                    .map_err(|_| NbtError::InvalidTaggedValue(value.to_string()))?;
                validate_tag_id(element_type)?;
                let values = value_array(
                    fields
                        .get("values")
                        .ok_or_else(|| NbtError::InvalidTaggedValue(value.to_string()))?,
                )?;
                check_collection(values.len())?;
                if element_type == TAG_END && !values.is_empty() {
                    return Err(NbtError::EndElementList);
                }
                let values = values
                    .iter()
                    .map(Self::from_json_value)
                    .collect::<Result<Vec<_>, _>>()?;
                if values.iter().any(|item| item.tag_id() != element_type) {
                    return Err(NbtError::HeterogeneousList);
                }
                Ok(Self::List {
                    element_type,
                    values,
                })
            }
            _ => Err(NbtError::InvalidTaggedValue(kind.to_owned())),
        }
    }
}

/// Decode an anonymous network-NBT root from a packet reader.
pub fn decode_anonymous(reader: &mut Reader<'_>) -> Result<NbtValue, NbtError> {
    let start = reader.position();
    let tag = reader.u8()?;
    let value = if tag == TAG_END {
        NbtValue::End
    } else {
        decode_payload(reader, tag, 0, start)?
    };
    check_read_budget(reader, start, 0)?;
    Ok(value)
}

/// Decode an optional anonymous network-NBT root.
pub fn decode_optional(reader: &mut Reader<'_>) -> Result<NbtValue, NbtError> {
    if reader.u8()? == 0 {
        Ok(NbtValue::End)
    } else {
        decode_anonymous(reader)
    }
}

/// Encode an anonymous network-NBT root.
pub fn encode_anonymous(writer: &mut Writer, value: &NbtValue) -> Result<(), NbtError> {
    let start = writer.len();
    writer.u8(value.tag_id());
    if value.tag_id() != TAG_END {
        encode_payload(writer, value, 0, start)?;
    }
    check_write_budget(writer, start)
}

/// Encode an optional anonymous network-NBT root.
pub fn encode_optional(writer: &mut Writer, value: &NbtValue) -> Result<(), NbtError> {
    if matches!(value, NbtValue::End) {
        writer.u8(0);
    } else {
        writer.u8(1);
        encode_anonymous(writer, value)?;
    }
    Ok(())
}

fn decode_payload(
    reader: &mut Reader<'_>,
    tag: u8,
    depth: usize,
    budget_start: usize,
) -> Result<NbtValue, NbtError> {
    check_depth(depth)?;
    let value = match tag {
        TAG_BYTE => NbtValue::Byte(reader.i8()?),
        TAG_SHORT => NbtValue::Short(reader.i16()?),
        TAG_INT => NbtValue::Int(reader.i32()?),
        TAG_LONG => NbtValue::Long(reader.i64()?),
        TAG_FLOAT => NbtValue::Float(reader.f32()?),
        TAG_DOUBLE => NbtValue::Double(reader.f64()?),
        TAG_BYTE_ARRAY => {
            let length = read_length(reader)?;
            check_array_budget(reader, budget_start, length, 1)?;
            NbtValue::ByteArray(
                reader
                    .read(length)?
                    .iter()
                    .map(|value| *value as i8)
                    .collect(),
            )
        }
        TAG_STRING => NbtValue::String(read_string(reader, budget_start)?),
        TAG_LIST => {
            let element_type = reader.u8()?;
            validate_tag_id(element_type)?;
            let length = read_length(reader)?;
            if element_type == TAG_END && length != 0 {
                return Err(NbtError::EndElementList);
            }
            let mut values = Vec::with_capacity(length.min(16_384));
            for _ in 0..length {
                values.push(decode_payload(
                    reader,
                    element_type,
                    depth + 1,
                    budget_start,
                )?);
            }
            NbtValue::List {
                element_type,
                values,
            }
        }
        TAG_COMPOUND => {
            let mut values = BTreeMap::new();
            loop {
                let child_tag = reader.u8()?;
                if child_tag == TAG_END {
                    break;
                }
                validate_tag_id(child_tag)?;
                if values.len() >= MAX_COLLECTION_ITEMS {
                    return Err(NbtError::CollectionTooLarge {
                        actual: values.len() + 1,
                        limit: MAX_COLLECTION_ITEMS,
                    });
                }
                let name = read_string(reader, budget_start)?;
                let value = decode_payload(reader, child_tag, depth + 1, budget_start)?;
                values.insert(name, value);
                check_read_budget(reader, budget_start, 0)?;
            }
            NbtValue::Compound(values)
        }
        TAG_INT_ARRAY => {
            let length = read_length(reader)?;
            check_array_budget(reader, budget_start, length, 4)?;
            let mut values = Vec::with_capacity(length.min(16_384));
            for _ in 0..length {
                values.push(reader.i32()?);
            }
            NbtValue::IntArray(values)
        }
        TAG_LONG_ARRAY => {
            let length = read_length(reader)?;
            check_array_budget(reader, budget_start, length, 8)?;
            let mut values = Vec::with_capacity(length.min(16_384));
            for _ in 0..length {
                values.push(reader.i64()?);
            }
            NbtValue::LongArray(values)
        }
        other => return Err(NbtError::UnknownTag(other)),
    };
    check_read_budget(reader, budget_start, 0)?;
    Ok(value)
}

fn encode_payload(
    writer: &mut Writer,
    value: &NbtValue,
    depth: usize,
    budget_start: usize,
) -> Result<(), NbtError> {
    check_depth(depth)?;
    match value {
        NbtValue::End => {}
        NbtValue::Byte(value) => writer.i8(*value),
        NbtValue::Short(value) => writer.i16(*value),
        NbtValue::Int(value) => writer.i32(*value),
        NbtValue::Long(value) => writer.i64(*value),
        NbtValue::Float(value) => writer.f32(*value),
        NbtValue::Double(value) => writer.f64(*value),
        NbtValue::ByteArray(values) => {
            check_collection(values.len())?;
            write_length(writer, values.len())?;
            for value in values {
                writer.i8(*value);
            }
        }
        NbtValue::String(value) => write_string(writer, value)?,
        NbtValue::List {
            element_type,
            values,
        } => {
            validate_tag_id(*element_type)?;
            check_collection(values.len())?;
            if *element_type == TAG_END && !values.is_empty() {
                return Err(NbtError::EndElementList);
            }
            if values.iter().any(|item| item.tag_id() != *element_type) {
                return Err(NbtError::HeterogeneousList);
            }
            writer.u8(*element_type);
            write_length(writer, values.len())?;
            for value in values {
                encode_payload(writer, value, depth + 1, budget_start)?;
            }
        }
        NbtValue::Compound(values) => {
            check_collection(values.len())?;
            for (name, value) in values {
                if value.tag_id() == TAG_END {
                    return Err(NbtError::UnsupportedValue(
                        "TAG_End is only valid as a root or an empty-list element type".into(),
                    ));
                }
                writer.u8(value.tag_id());
                write_string(writer, name)?;
                encode_payload(writer, value, depth + 1, budget_start)?;
            }
            writer.u8(TAG_END);
        }
        NbtValue::IntArray(values) => {
            check_collection(values.len())?;
            write_length(writer, values.len())?;
            for value in values {
                writer.i32(*value);
            }
        }
        NbtValue::LongArray(values) => {
            check_collection(values.len())?;
            write_length(writer, values.len())?;
            for value in values {
                writer.i64(*value);
            }
        }
    }
    check_write_budget(writer, budget_start)
}

fn validate_tag_id(tag: u8) -> Result<(), NbtError> {
    if tag <= TAG_LONG_ARRAY {
        Ok(())
    } else {
        Err(NbtError::UnknownTag(tag))
    }
}

fn read_length(reader: &mut Reader<'_>) -> Result<usize, NbtError> {
    let raw = reader.i32()?;
    if raw < 0 {
        return Err(NbtError::NegativeLength(raw));
    }
    let length = raw as usize;
    check_collection(length)?;
    Ok(length)
}

fn write_length(writer: &mut Writer, length: usize) -> Result<(), NbtError> {
    check_collection(length)?;
    let length = i32::try_from(length).map_err(|_| NbtError::CollectionTooLarge {
        actual: length,
        limit: MAX_COLLECTION_ITEMS,
    })?;
    writer.i32(length);
    Ok(())
}

fn check_collection(length: usize) -> Result<(), NbtError> {
    if length > MAX_COLLECTION_ITEMS {
        return Err(NbtError::CollectionTooLarge {
            actual: length,
            limit: MAX_COLLECTION_ITEMS,
        });
    }
    Ok(())
}

fn check_depth(depth: usize) -> Result<(), NbtError> {
    if depth > MAX_DEPTH {
        Err(NbtError::NestingLimit)
    } else {
        Ok(())
    }
}

fn check_array_budget(
    reader: &Reader<'_>,
    start: usize,
    length: usize,
    element_bytes: usize,
) -> Result<(), NbtError> {
    let additional = length
        .checked_mul(element_bytes)
        .ok_or(NbtError::SizeLimit)?;
    check_read_budget(reader, start, additional)
}

fn check_read_budget(reader: &Reader<'_>, start: usize, additional: usize) -> Result<(), NbtError> {
    let consumed = reader
        .position()
        .checked_sub(start)
        .ok_or(NbtError::SizeLimit)?;
    if consumed
        .checked_add(additional)
        .is_none_or(|size| size > MAX_NBT_BYTES)
    {
        Err(NbtError::SizeLimit)
    } else {
        Ok(())
    }
}

fn check_write_budget(writer: &Writer, start: usize) -> Result<(), NbtError> {
    if writer.len().saturating_sub(start) > MAX_NBT_BYTES {
        Err(NbtError::SizeLimit)
    } else {
        Ok(())
    }
}

fn read_string(reader: &mut Reader<'_>, budget_start: usize) -> Result<String, NbtError> {
    let length = usize::from(reader.u16()?);
    check_read_budget(reader, budget_start, length)?;
    decode_modified_utf8(reader.read(length)?)
}

fn write_string(writer: &mut Writer, value: &str) -> Result<(), NbtError> {
    let mut bytes = Vec::with_capacity(value.len());
    for unit in value.encode_utf16() {
        match unit {
            0 => bytes.extend_from_slice(&[0xC0, 0x80]),
            0x0001..=0x007F => bytes.push(unit as u8),
            0x0080..=0x07FF => {
                bytes.push((0xC0 | (unit >> 6)) as u8);
                bytes.push((0x80 | (unit & 0x3F)) as u8);
            }
            _ => {
                bytes.push((0xE0 | (unit >> 12)) as u8);
                bytes.push((0x80 | ((unit >> 6) & 0x3F)) as u8);
                bytes.push((0x80 | (unit & 0x3F)) as u8);
            }
        }
        if bytes.len() > u16::MAX as usize {
            return Err(NbtError::StringTooLong);
        }
    }
    writer.u16(bytes.len() as u16);
    writer.write(&bytes);
    Ok(())
}

fn decode_modified_utf8(bytes: &[u8]) -> Result<String, NbtError> {
    let mut units = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let first = bytes[index];
        match first {
            0x01..=0x7F => {
                units.push(u16::from(first));
                index += 1;
            }
            0xC0..=0xDF => {
                if index + 1 >= bytes.len() {
                    return Err(NbtError::InvalidModifiedUtf8);
                }
                let second = bytes[index + 1];
                if second & 0xC0 != 0x80 {
                    return Err(NbtError::InvalidModifiedUtf8);
                }
                let unit = (u16::from(first & 0x1F) << 6) | u16::from(second & 0x3F);
                if (unit == 0 && (first != 0xC0 || second != 0x80)) || (unit != 0 && unit < 0x80) {
                    return Err(NbtError::InvalidModifiedUtf8);
                }
                units.push(unit);
                index += 2;
            }
            0xE0..=0xEF => {
                if index + 2 >= bytes.len() {
                    return Err(NbtError::InvalidModifiedUtf8);
                }
                let second = bytes[index + 1];
                let third = bytes[index + 2];
                if second & 0xC0 != 0x80 || third & 0xC0 != 0x80 {
                    return Err(NbtError::InvalidModifiedUtf8);
                }
                let unit = (u16::from(first & 0x0F) << 12)
                    | (u16::from(second & 0x3F) << 6)
                    | u16::from(third & 0x3F);
                if unit < 0x0800 {
                    return Err(NbtError::InvalidModifiedUtf8);
                }
                units.push(unit);
                index += 3;
            }
            _ => return Err(NbtError::InvalidModifiedUtf8),
        }
    }
    String::from_utf16(&units).map_err(|_| NbtError::InvalidModifiedUtf8)
}

fn tagged(kind: &str, value: Value) -> Value {
    let mut descriptor = Map::with_capacity(2);
    descriptor.insert("type".into(), Value::String(kind.to_owned()));
    descriptor.insert("value".into(), value);
    let mut outer = Map::with_capacity(1);
    outer.insert(MARKER.into(), Value::Object(descriptor));
    Value::Object(outer)
}

fn marker_payload(value: &Value) -> Option<&Value> {
    let outer = value.as_object()?;
    if outer.len() != 1 {
        return None;
    }
    outer.get(MARKER)
}

fn value_array(value: &Value) -> Result<&Vec<Value>, NbtError> {
    value
        .as_array()
        .ok_or_else(|| NbtError::InvalidTaggedValue(value.to_string()))
}

fn value_i64(value: &Value) -> Result<i64, NbtError> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|number| i64::try_from(number).ok()))
        .ok_or(NbtError::IntegerOutOfRange)
}

fn value_u64(value: &Value) -> Result<u64, NbtError> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|number| u64::try_from(number).ok()))
        .ok_or(NbtError::IntegerOutOfRange)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::{
        MARKER, NbtValue, decode_anonymous, decode_optional, encode_anonymous, encode_optional,
    };
    use crate::protocol::{Reader, Writer};

    fn sample_value() -> NbtValue {
        let mut nested = BTreeMap::new();
        nested.insert("count".into(), NbtValue::Byte(3));
        nested.insert("precise".into(), NbtValue::Float(1.25));
        nested.insert("longs".into(), NbtValue::LongArray(vec![1, -2, 3]));
        let mut root = BTreeMap::new();
        root.insert(
            "message".into(),
            NbtValue::String("Null \0 snow 雪 emoji 🧭".into()),
        );
        root.insert("short".into(), NbtValue::Short(20));
        root.insert("nested".into(), NbtValue::Compound(nested));
        root.insert(
            "typed_list".into(),
            NbtValue::List {
                element_type: 2,
                values: vec![NbtValue::Short(1), NbtValue::Short(2)],
            },
        );
        root.insert("empty_ints".into(), NbtValue::IntArray(vec![]));
        root.insert(
            "empty_list".into(),
            NbtValue::List {
                element_type: 3,
                values: vec![],
            },
        );
        NbtValue::Compound(root)
    }

    #[test]
    fn anonymous_compound_round_trips_all_nbt_tag_types_losslessly() {
        let input = sample_value();
        let mut writer = Writer::new();
        encode_anonymous(&mut writer, &input).unwrap();
        let bytes = writer.into_inner();
        let mut reader = Reader::new(&bytes);
        let output = decode_anonymous(&mut reader).unwrap();
        assert_eq!(output, input);
        assert!(reader.is_empty());
    }

    #[test]
    fn tagged_json_round_trip_preserves_numeric_widths_and_arrays() {
        let input = sample_value();
        let json = input.to_json_value();
        let output = NbtValue::from_json_value(&json).unwrap();
        assert_eq!(output, input);
    }

    #[test]
    fn compound_with_reserved_marker_key_is_escaped() {
        let mut values = BTreeMap::new();
        values.insert(MARKER.to_owned(), NbtValue::String("user-data".into()));
        values.insert("answer".into(), NbtValue::Int(42));
        let input = NbtValue::Compound(values);
        let json = input.to_json_value();
        assert_eq!(NbtValue::from_json_value(&json).unwrap(), input);
    }

    #[test]
    fn optional_root_has_a_presence_byte() {
        let mut absent = Writer::new();
        encode_optional(&mut absent, &NbtValue::End).unwrap();
        assert_eq!(absent.as_slice(), &[0]);
        let mut absent_reader = Reader::new(absent.as_slice());
        assert_eq!(decode_optional(&mut absent_reader).unwrap(), NbtValue::End);

        let input = NbtValue::Compound(BTreeMap::from([(
            "text".into(),
            NbtValue::String("hello".into()),
        )]));
        let mut present = Writer::new();
        encode_optional(&mut present, &input).unwrap();
        let mut present_reader = Reader::new(present.as_slice());
        assert_eq!(decode_optional(&mut present_reader).unwrap(), input);
    }

    #[test]
    fn empty_lists_preserve_their_element_type() {
        let input = NbtValue::List {
            element_type: 4,
            values: vec![],
        };
        let mut writer = Writer::new();
        encode_anonymous(&mut writer, &input).unwrap();
        let mut reader = Reader::new(writer.as_slice());
        assert_eq!(decode_anonymous(&mut reader).unwrap(), input);
    }

    #[test]
    fn rejects_invalid_list_end_tag() {
        let bytes = [9, 0, 0, 0, 0, 1];
        let mut reader = Reader::new(&bytes);
        assert!(decode_anonymous(&mut reader).is_err());
    }

    #[test]
    fn rejects_invalid_modified_utf8() {
        // An overlong two-byte encoding for ASCII 'A' is forbidden.
        let bytes = [8, 0, 2, 0xC1, 0x81];
        let mut reader = Reader::new(&bytes);
        assert!(decode_anonymous(&mut reader).is_err());
    }

    #[test]
    fn tagged_format_is_stable_for_simple_agent_authored_values() {
        let input = json!({"name":"bot","health":20,"alive":true});
        let nbt = NbtValue::from_json_value(&input).unwrap();
        assert_eq!(
            nbt,
            NbtValue::Compound(BTreeMap::from([
                ("name".into(), NbtValue::String("bot".into())),
                ("health".into(), NbtValue::Int(20)),
                ("alive".into(), NbtValue::Byte(1)),
            ]))
        );
    }
}
