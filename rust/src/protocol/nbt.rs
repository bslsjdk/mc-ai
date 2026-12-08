//! Minecraft network NBT for Java Edition 1.20.5+.
//!
//! Network roots are anonymous: a single tag-type byte followed by the
//! payload. Optional roots add a presence byte before that representation.
//! Values use serde_json's natural representation (objects, arrays, strings,
//! booleans and numbers). Numeric NBT widths are normalized on decode; when
//! encoding, integers use TAG_Int when possible and TAG_Long otherwise.

use serde_json::{Map, Number, Value};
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

const MAX_DEPTH: usize = 128;
const MAX_COLLECTION_ITEMS: usize = 1_000_000;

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
    #[error("NBT nesting exceeds the maximum depth of 128")]
    NestingLimit,
    #[error("NBT string exceeds the 65535-byte wire limit")]
    StringTooLong,
    #[error("invalid modified UTF-8 in NBT string")]
    InvalidModifiedUtf8,
    #[error("unsupported JSON value for NBT: {0}")]
    UnsupportedValue(String),
    #[error("NBT list contains values with incompatible tag types")]
    HeterogeneousList,
    #[error("NBT numeric value is outside the supported signed range")]
    IntegerOutOfRange,
}

/// Decode an anonymous network-NBT root from a packet reader.
pub fn decode_anonymous(reader: &mut Reader<'_>) -> Result<Value, NbtError> {
    let tag = reader.u8()?;
    if tag == TAG_END {
        return Ok(Value::Null);
    }
    decode_payload(reader, tag, 0)
}

/// Decode an optional anonymous network-NBT root.
pub fn decode_optional(reader: &mut Reader<'_>) -> Result<Value, NbtError> {
    if reader.u8()? == 0 {
        Ok(Value::Null)
    } else {
        decode_anonymous(reader)
    }
}

/// Encode an anonymous network-NBT root.
pub fn encode_anonymous(writer: &mut Writer, value: &Value) -> Result<(), NbtError> {
    if value.is_null() {
        writer.u8(TAG_END);
        return Ok(());
    }
    let tag = infer_tag(value)?;
    writer.u8(tag);
    encode_payload(writer, value, tag, 0)
}

/// Encode an optional anonymous network-NBT root.
pub fn encode_optional(writer: &mut Writer, value: &Value) -> Result<(), NbtError> {
    if value.is_null() {
        writer.u8(0);
    } else {
        writer.u8(1);
        encode_anonymous(writer, value)?;
    }
    Ok(())
}

fn decode_payload(reader: &mut Reader<'_>, tag: u8, depth: usize) -> Result<Value, NbtError> {
    check_depth(depth)?;
    Ok(match tag {
        TAG_BYTE => Value::from(reader.i8()?),
        TAG_SHORT => Value::from(reader.i16()?),
        TAG_INT => Value::from(reader.i32()?),
        TAG_LONG => Value::from(reader.i64()?),
        TAG_FLOAT => finite_number(f64::from(reader.f32()?))?,
        TAG_DOUBLE => finite_number(reader.f64()?)?,
        TAG_BYTE_ARRAY => {
            let length = read_length(reader)?;
            let bytes = reader.read(length)?;
            Value::Array(
                bytes
                    .iter()
                    .map(|value| Value::from(*value as i8))
                    .collect(),
            )
        }
        TAG_STRING => Value::String(read_string(reader)?),
        TAG_LIST => {
            let element_tag = reader.u8()?;
            let length = read_length(reader)?;
            if element_tag == TAG_END && length != 0 {
                return Err(NbtError::EndElementList);
            }
            if element_tag != TAG_END && !(TAG_BYTE..=TAG_LONG_ARRAY).contains(&element_tag) {
                return Err(NbtError::UnknownTag(element_tag));
            }
            let mut values = Vec::with_capacity(length.min(16_384));
            for _ in 0..length {
                values.push(decode_payload(reader, element_tag, depth + 1)?);
            }
            Value::Array(values)
        }
        TAG_COMPOUND => {
            let mut object = Map::new();
            let mut count = 0_usize;
            loop {
                let child_tag = reader.u8()?;
                if child_tag == TAG_END {
                    break;
                }
                if !(TAG_BYTE..=TAG_LONG_ARRAY).contains(&child_tag) {
                    return Err(NbtError::UnknownTag(child_tag));
                }
                count += 1;
                check_collection(count)?;
                let name = read_string(reader)?;
                let value = decode_payload(reader, child_tag, depth + 1)?;
                object.insert(name, value);
            }
            Value::Object(object)
        }
        TAG_INT_ARRAY => {
            let length = read_length(reader)?;
            let mut values = Vec::with_capacity(length.min(16_384));
            for _ in 0..length {
                values.push(Value::from(reader.i32()?));
            }
            Value::Array(values)
        }
        TAG_LONG_ARRAY => {
            let length = read_length(reader)?;
            let mut values = Vec::with_capacity(length.min(16_384));
            for _ in 0..length {
                values.push(Value::from(reader.i64()?));
            }
            Value::Array(values)
        }
        other => return Err(NbtError::UnknownTag(other)),
    })
}

fn encode_payload(
    writer: &mut Writer,
    value: &Value,
    tag: u8,
    depth: usize,
) -> Result<(), NbtError> {
    check_depth(depth)?;
    match tag {
        TAG_BYTE => {
            let number = if let Some(boolean) = value.as_bool() {
                if boolean { 1 } else { 0 }
            } else {
                value.as_i64().ok_or_else(|| unsupported(value))?
            };
            writer.i8(i8::try_from(number).map_err(|_| NbtError::IntegerOutOfRange)?);
        }
        TAG_SHORT => {
            let number = value.as_i64().ok_or_else(|| unsupported(value))?;
            writer.i16(i16::try_from(number).map_err(|_| NbtError::IntegerOutOfRange)?);
        }
        TAG_INT => {
            let number = value.as_i64().ok_or_else(|| unsupported(value))?;
            writer.i32(i32::try_from(number).map_err(|_| NbtError::IntegerOutOfRange)?);
        }
        TAG_LONG => writer.i64(value.as_i64().ok_or(NbtError::IntegerOutOfRange)?),
        TAG_FLOAT => writer.f32(value.as_f64().ok_or_else(|| unsupported(value))? as f32),
        TAG_DOUBLE => writer.f64(value.as_f64().ok_or_else(|| unsupported(value))?),
        TAG_BYTE_ARRAY => {
            let values = value.as_array().ok_or_else(|| unsupported(value))?;
            write_length(writer, values.len())?;
            for item in values {
                let number = item.as_i64().ok_or_else(|| unsupported(item))?;
                writer.i8(i8::try_from(number).map_err(|_| NbtError::IntegerOutOfRange)?);
            }
        }
        TAG_STRING => write_string(writer, value.as_str().ok_or_else(|| unsupported(value))?)?,
        TAG_LIST => {
            let values = value.as_array().ok_or_else(|| unsupported(value))?;
            check_collection(values.len())?;
            let element_tag = if values.is_empty() {
                TAG_END
            } else {
                let first = infer_tag(&values[0])?;
                for item in &values[1..] {
                    if infer_tag(item)? != first {
                        return Err(NbtError::HeterogeneousList);
                    }
                }
                first
            };
            writer.u8(element_tag);
            write_length(writer, values.len())?;
            for item in values {
                encode_payload(writer, item, element_tag, depth + 1)?;
            }
        }
        TAG_COMPOUND => {
            let object = value.as_object().ok_or_else(|| unsupported(value))?;
            check_collection(object.len())?;
            for (name, item) in object {
                let child_tag = infer_tag(item)?;
                writer.u8(child_tag);
                write_string(writer, name)?;
                encode_payload(writer, item, child_tag, depth + 1)?;
            }
            writer.u8(TAG_END);
        }
        TAG_INT_ARRAY => {
            let values = value.as_array().ok_or_else(|| unsupported(value))?;
            write_length(writer, values.len())?;
            for item in values {
                let number = item.as_i64().ok_or_else(|| unsupported(item))?;
                writer.i32(i32::try_from(number).map_err(|_| NbtError::IntegerOutOfRange)?);
            }
        }
        TAG_LONG_ARRAY => {
            let values = value.as_array().ok_or_else(|| unsupported(value))?;
            write_length(writer, values.len())?;
            for item in values {
                writer.i64(item.as_i64().ok_or(NbtError::IntegerOutOfRange)?);
            }
        }
        other => return Err(NbtError::UnknownTag(other)),
    }
    Ok(())
}

fn infer_tag(value: &Value) -> Result<u8, NbtError> {
    match value {
        Value::Null => Err(NbtError::UnsupportedValue(
            "null cannot be a child tag".into(),
        )),
        Value::Bool(_) => Ok(TAG_BYTE),
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                if i32::try_from(integer).is_ok() {
                    Ok(TAG_INT)
                } else {
                    Ok(TAG_LONG)
                }
            } else if number.as_u64().is_some() {
                Ok(TAG_LONG)
            } else {
                Ok(TAG_DOUBLE)
            }
        }
        Value::String(_) => Ok(TAG_STRING),
        Value::Array(_) => Ok(TAG_LIST),
        Value::Object(_) => Ok(TAG_COMPOUND),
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
        return Err(NbtError::NestingLimit);
    }
    Ok(())
}

fn read_string(reader: &mut Reader<'_>) -> Result<String, NbtError> {
    let length = usize::from(reader.u16()?);
    let bytes = reader.read(length)?;
    decode_modified_utf8(bytes)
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
                if unit == 0 && (first != 0xC0 || second != 0x80) {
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
                units.push(
                    (u16::from(first & 0x0F) << 12)
                        | (u16::from(second & 0x3F) << 6)
                        | u16::from(third & 0x3F),
                );
                index += 3;
            }
            _ => return Err(NbtError::InvalidModifiedUtf8),
        }
    }
    Ok(String::from_utf16_lossy(&units))
}

fn finite_number(value: f64) -> Result<Value, NbtError> {
    Number::from_f64(value)
        .map(Value::Number)
        .ok_or_else(|| NbtError::UnsupportedValue("non-finite floating-point number".into()))
}

fn unsupported(value: &Value) -> NbtError {
    NbtError::UnsupportedValue(value.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{decode_anonymous, decode_optional, encode_anonymous, encode_optional};
    use crate::protocol::{Reader, Writer};

    #[test]
    fn anonymous_compound_round_trips_nested_values_and_modified_utf8() {
        let input = json!({
            "message": "Null \u{0000} and snow 雪 and emoji 🧭",
            "health": 20,
            "large": 9_000_000_000_i64,
            "flags": [1, 0, 1],
            "nested": {"x": 1.25, "items": ["a", "b"]}
        });
        let mut writer = Writer::new();
        encode_anonymous(&mut writer, &input).unwrap();
        let bytes = writer.into_inner();
        let mut reader = Reader::new(&bytes);
        let output = decode_anonymous(&mut reader).unwrap();
        assert_eq!(output, input);
        assert!(reader.is_empty());
    }

    #[test]
    fn optional_root_has_a_presence_byte() {
        let mut absent = Writer::new();
        encode_optional(&mut absent, &Value::Null).unwrap();
        assert_eq!(absent.as_slice(), &[0]);
        let mut absent_reader = Reader::new(absent.as_slice());
        assert!(decode_optional(&mut absent_reader).unwrap().is_null());

        let input = json!({"text": "hello"});
        let mut present = Writer::new();
        encode_optional(&mut present, &input).unwrap();
        let mut present_reader = Reader::new(present.as_slice());
        assert_eq!(decode_optional(&mut present_reader).unwrap(), input);
    }

    #[test]
    fn rejects_invalid_list_end_tag() {
        // TAG_List, TAG_End, length=1 is forbidden by the NBT format.
        let bytes = [9, 0, 0, 0, 0, 1];
        let mut reader = Reader::new(&bytes);
        assert!(decode_anonymous(&mut reader).is_err());
    }
}


