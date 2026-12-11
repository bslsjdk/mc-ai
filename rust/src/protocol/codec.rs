//! Execution engine for compiled packet type plans.
//!
//! The codec walks immutable TypePlan nodes; it never reparses protocol JSON.
//! Scope frames hold only the fields needed by count/switch expressions.
//! Unsupported native/NBT nodes fail explicitly rather than emitting guessed
//! bytes.

use serde_json::{Map, Number, Value};
use thiserror::Error;

use super::schema::{BitFieldPlan, CountPlan, FieldPlan, PacketDef, StateSchema, TypePlan};
use super::{ProtocolError, Reader, Writer};

const MAX_SEQUENCE_ITEMS: usize = 1_000_000;
const MAX_NESTING: usize = 128;

/// Failure while encoding or decoding a schema-compiled packet.
#[derive(Debug, Error)]
pub enum CodecError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error(transparent)]
    Nbt(#[from] super::nbt::NbtError),
    #[error("unsupported protocol type node: {0}")]
    UnsupportedType(String),
    #[error("invalid value for {context}: {value}")]
    InvalidValue {
        context: &'static str,
        value: String,
    },
    #[error("required packet field is missing: {0}")]
    MissingField(String),
    #[error("packet sequence length {actual} exceeds limit {limit}")]
    SequenceTooLong { actual: usize, limit: usize },
    #[error("protocol type nesting exceeds the maximum of 128")]
    NestingLimit,
    #[error("packet has {0} trailing bytes after decoding")]
    TrailingBytes(usize),
    #[error("compiled recursive type reference is missing: {0}")]
    MissingTypeReference(String),
}

/// Decode one packet body using a previously compiled state/direction schema.
/// The payload excludes the outer packet ID VarInt.
pub fn decode_packet(
    state: &StateSchema,
    packet: &PacketDef,
    payload: &[u8],
) -> Result<Value, CodecError> {
    if matches!(&packet.plan, TypePlan::Void) {
        if !payload.is_empty() {
            return Err(CodecError::TrailingBytes(payload.len()));
        }
        return Ok(Value::Object(Map::new()));
    }

    let mut reader = Reader::new(payload);
    let mut scope = Scope::default();
    let value = decode_type(&packet.plan, &mut reader, &mut scope, state, 0)?;
    let remaining = reader.remaining();
    if remaining != 0 {
        return Err(CodecError::TrailingBytes(remaining));
    }
    Ok(value)
}

/// Encode one packet body. The outer packet ID and frame are added by the
/// connection/transport layer.
pub fn encode_packet(
    state: &StateSchema,
    packet: &PacketDef,
    payload: &Value,
) -> Result<Vec<u8>, CodecError> {
    if matches!(&packet.plan, TypePlan::Void) {
        return Ok(Vec::new());
    }
    let mut writer = Writer::new();
    let mut scope = Scope::default();
    encode_type(&packet.plan, payload, &mut writer, &mut scope, state, 0)?;
    Ok(writer.into_inner())
}

#[derive(Default)]
struct Scope {
    frames: Vec<Map<String, Value>>,
}

impl Scope {
    fn push(&mut self) {
        self.frames.push(Map::new());
    }

    fn push_object(&mut self, value: &Value) {
        self.frames
            .push(value.as_object().cloned().unwrap_or_else(Map::new));
    }

    fn pop(&mut self) {
        self.frames.pop();
    }

    fn insert(&mut self, name: &str, value: Value) {
        if let Some(frame) = self.frames.last_mut() {
            frame.insert(name.to_owned(), value);
        }
    }

    fn merge_object(&mut self, value: &Value) {
        let Some(object) = value.as_object() else {
            return;
        };
        if let Some(frame) = self.frames.last_mut() {
            for (key, value) in object {
                frame.insert(key.clone(), value.clone());
            }
        }
    }

    fn get(&self, path: &str) -> Option<&Value> {
        if self.frames.is_empty() {
            return None;
        }

        let mut depth = if path.starts_with('/') {
            0
        } else {
            self.frames.len() - 1
        };
        let mut parts = path.split('/').filter(|part| !part.is_empty()).peekable();

        while let Some(part) = parts.peek().copied() {
            if part == ".." {
                depth = depth.saturating_sub(1);
                parts.next();
            } else if part == "." {
                parts.next();
            } else {
                break;
            }
        }

        let first = parts.next()?;
        let mut current = self.frames.get(depth)?.get(first)?;
        for part in parts {
            current = match current {
                Value::Object(object) => object.get(part)?,
                Value::Array(array) => array.get(part.parse::<usize>().ok()?)?,
                _ => return None,
            };
        }
        Some(current)
    }
}

fn decode_type(
    plan: &TypePlan,
    reader: &mut Reader<'_>,
    scope: &mut Scope,
    state: &StateSchema,
    depth: usize,
) -> Result<Value, CodecError> {
    if depth > MAX_NESTING {
        return Err(CodecError::NestingLimit);
    }

    Ok(match plan {
        TypePlan::Void => Value::Null,
        TypePlan::VarInt | TypePlan::OptVarInt => {
            let value = reader.varint()?;
            if matches!(plan, TypePlan::OptVarInt) && value == -1 {
                Value::Null
            } else {
                Value::from(value)
            }
        }
        TypePlan::VarLong => Value::from(reader.varlong()?),
        TypePlan::Bool => Value::Bool(reader.u8()? != 0),
        TypePlan::I8 => Value::from(reader.i8()?),
        TypePlan::U8 => Value::from(reader.u8()?),
        TypePlan::I16 => Value::from(reader.i16()?),
        TypePlan::U16 => Value::from(reader.u16()?),
        TypePlan::I32 => Value::from(reader.i32()?),
        TypePlan::U32 => Value::from(reader.u32()?),
        TypePlan::I64 => Value::from(reader.i64()?),
        TypePlan::U64 => Value::from(reader.u64()?),
        TypePlan::F32 => number_value(f64::from(reader.f32()?))?,
        TypePlan::F64 => number_value(reader.f64()?)?,
        TypePlan::String(count) => {
            let length = decode_count(count, reader, scope, state, depth + 1)?;
            Value::String(String::from_utf8_lossy(reader.read(length)?).into_owned())
        }
        TypePlan::Buffer(count) | TypePlan::ByteArray(count) => {
            let length = decode_count(count, reader, scope, state, depth + 1)?;
            bytes_value(reader.read(length)?)
        }
        TypePlan::RestBuffer => bytes_value(reader.rest()),
        TypePlan::Uuid => Value::String(format_uuid(reader.read(16)?)),
        TypePlan::Array { count, element } => {
            let length = decode_count(count, reader, scope, state, depth + 1)?;
            check_sequence_length(length)?;
            let mut values = Vec::with_capacity(length.min(16_384));
            for _ in 0..length {
                values.push(decode_type(element, reader, scope, state, depth + 1)?);
            }
            Value::Array(values)
        }
        TypePlan::Container(fields) => {
            let mut object = Map::with_capacity(fields.len());
            scope.push();
            for field in fields {
                let value = decode_field(field, reader, scope, state, depth + 1)?;
                if let Some(name) = &field.name {
                    object.insert(name.clone(), value.clone());
                    scope.insert(name, value);
                } else {
                    merge_anonymous(&mut object, &value);
                    scope.merge_object(&value);
                }
            }
            scope.pop();
            Value::Object(object)
        }
        TypePlan::Switch {
            compare_to,
            cases,
            default,
        } => {
            let selected = compare_to
                .as_deref()
                .and_then(|path| scope.get(path))
                .map(switch_key)
                .and_then(|key| cases.get(&key))
                .unwrap_or(default);
            decode_type(selected, reader, scope, state, depth + 1)?
        }
        TypePlan::Mapper { base, mappings } => {
            let raw = decode_type(base, reader, scope, state, depth + 1)?;
            mappings.get(&value_key(&raw)).cloned().unwrap_or(raw)
        }
        TypePlan::Option(inner) => {
            if reader.u8()? == 0 {
                Value::Null
            } else {
                decode_type(inner, reader, scope, state, depth + 1)?
            }
        }
        TypePlan::BitFlags { base, flags } => {
            if flags.len() > 64 {
                return Err(CodecError::UnsupportedType(
                    "bitflags wider than 64 bits".into(),
                ));
            }
            let raw = decode_type(base, reader, scope, state, depth + 1)?;
            let bits = value_to_u64(&raw, "bitflags")?;
            let mut object = Map::with_capacity(flags.len());
            for (index, name) in flags.iter().enumerate() {
                object.insert(name.clone(), Value::Bool((bits & (1_u64 << index)) != 0));
            }
            Value::Object(object)
        }
        TypePlan::BitField(fields) => decode_bitfield(fields, reader)?,
        TypePlan::AnonymousNbt => super::nbt::decode_anonymous(reader)?.to_json_value(),
        TypePlan::OptionalNbt => super::nbt::decode_optional(reader)?.to_json_value(),
        TypePlan::RegistryEntryHolder => {
            let encoded = reader.varint()?;
            if encoded == 0 {
                Value::Null
            } else if (encoded & 1) != 0 {
                Value::Object(Map::from_iter([(
                    "tag".to_owned(),
                    Value::from(encoded >> 1),
                )]))
            } else {
                Value::from((encoded - 2) >> 1)
            }
        }
        TypePlan::RegistryEntryHolderSet => {
            let first = reader.varint()?;
            if first != 0 {
                Value::Object(Map::from_iter([(
                    "single".to_owned(),
                    Value::from(first - 2),
                )]))
            } else {
                let count = read_non_negative_varint(reader, "registry holder set")?;
                check_sequence_length(count)?;
                if count == 1 {
                    Value::Object(Map::from_iter([(
                        "single".to_owned(),
                        Value::from(reader.varint()?),
                    )]))
                } else {
                    let mut values = Vec::with_capacity(count.min(16_384));
                    for _ in 0..count {
                        values.push(Value::from(reader.varint()?));
                    }
                    Value::Object(Map::from_iter([
                        ("values".to_owned(), Value::Array(values)),
                        ("empty".to_owned(), Value::from(reader.varint()?)),
                    ]))
                }
            }
        }
        TypePlan::Tags => {
            let count = read_non_negative_varint(reader, "tag list")?;
            check_sequence_length(count)?;
            let mut tags = Vec::with_capacity(count.min(16_384));
            for _ in 0..count {
                let name_len = read_non_negative_varint(reader, "tag name length")?;
                check_sequence_length(name_len)?;
                let name = String::from_utf8_lossy(reader.read(name_len)?).into_owned();
                let entry_count = read_non_negative_varint(reader, "tag entry count")?;
                check_sequence_length(entry_count)?;
                let mut entries = Vec::with_capacity(entry_count.min(16_384));
                for _ in 0..entry_count {
                    entries.push(Value::from(reader.varint()?));
                }
                tags.push(Value::Object(Map::from_iter([
                    ("tagName".to_owned(), Value::String(name)),
                    ("entries".to_owned(), Value::Array(entries)),
                ])));
            }
            Value::Array(tags)
        }
        TypePlan::EntityMetadataLoop { end_value, element } => {
            let mut entries = Vec::new();
            loop {
                let key = reader.u8()?;
                if key == *end_value {
                    break;
                }
                check_sequence_length(entries.len() + 1)?;
                entries.push(decode_seeded_container(
                    element,
                    reader,
                    scope,
                    state,
                    depth + 1,
                    "key",
                    Value::from(key),
                )?);
            }
            Value::Array(entries)
        }
        TypePlan::TopBitSetTerminatedArray { element } => {
            let mut entries = Vec::new();
            loop {
                // Vanilla may encode an empty top-bit-terminated collection as
                // no bytes at all (not every implementation writes the 0
                // sentinel emitted by our canonical encoder). EOF is therefore
                // valid only before the first entry; after an entry, a missing
                // terminal flag remains a truncated/malformed collection.
                if entries.is_empty() && reader.is_empty() {
                    break;
                }
                let header = reader.u8()?;
                check_sequence_length(entries.len() + 1)?;
                let slot = i32::from(header & 0x7f) - 1;
                entries.push(decode_seeded_container(
                    element,
                    reader,
                    scope,
                    state,
                    depth + 1,
                    "slot",
                    Value::from(slot),
                )?);
                // The high bit is a continuation flag: set means another
                // element follows; clear means this was the final element.
                if (header & 0x80) == 0 {
                    break;
                }
            }
            Value::Array(entries)
        }
        TypePlan::Reference(name) => {
            let referenced = state
                .named_type(name)
                .ok_or_else(|| CodecError::MissingTypeReference(name.clone()))?;
            decode_type(referenced, reader, scope, state, depth + 1)?
        }
        TypePlan::Dynamic { .. } => {
            return Err(CodecError::UnsupportedType(type_name(plan)));
        }
    })
}

fn read_non_negative_varint(
    reader: &mut Reader<'_>,
    context: &'static str,
) -> Result<usize, CodecError> {
    let value = reader.varint()?;
    if value < 0 {
        return Err(invalid(context, &Value::from(value)));
    }
    Ok(value as usize)
}

fn decode_seeded_container(
    plan: &TypePlan,
    reader: &mut Reader<'_>,
    scope: &mut Scope,
    state: &StateSchema,
    depth: usize,
    seeded_name: &'static str,
    seeded_value: Value,
) -> Result<Value, CodecError> {
    let TypePlan::Container(fields) = plan else {
        return Err(CodecError::UnsupportedType(
            "seeded protocol list element must be a container".into(),
        ));
    };

    let mut object = Map::with_capacity(fields.len());
    object.insert(seeded_name.to_owned(), seeded_value.clone());
    scope.push();
    scope.insert(seeded_name, seeded_value);

    for field in fields {
        if field.name.as_deref() == Some(seeded_name) {
            continue;
        }
        let value = decode_field(field, reader, scope, state, depth + 1)?;
        if let Some(name) = &field.name {
            object.insert(name.clone(), value.clone());
            scope.insert(name, value);
        } else {
            merge_anonymous(&mut object, &value);
            scope.merge_object(&value);
        }
    }
    scope.pop();
    Ok(Value::Object(object))
}

fn encode_seeded_container(
    plan: &TypePlan,
    value: &Value,
    writer: &mut Writer,
    scope: &mut Scope,
    state: &StateSchema,
    depth: usize,
    seeded_name: &'static str,
) -> Result<(), CodecError> {
    let TypePlan::Container(fields) = plan else {
        return Err(CodecError::UnsupportedType(
            "seeded protocol list element must be a container".into(),
        ));
    };
    let object = value
        .as_object()
        .ok_or_else(|| invalid("seeded protocol container", value))?;
    scope.push_object(value);

    for field in fields {
        if field.name.as_deref() == Some(seeded_name) {
            continue;
        }
        let field_value = match &field.name {
            Some(name) => object
                .get(name)
                .ok_or_else(|| CodecError::MissingField(name.clone()))?,
            None => value,
        };
        encode_type(&field.ty, field_value, writer, scope, state, depth + 1)?;
    }
    scope.pop();
    Ok(())
}

fn decode_field(
    field: &FieldPlan,
    reader: &mut Reader<'_>,
    scope: &mut Scope,
    state: &StateSchema,
    depth: usize,
) -> Result<Value, CodecError> {
    decode_type(&field.ty, reader, scope, state, depth + 1)
}

fn encode_type(
    plan: &TypePlan,
    value: &Value,
    writer: &mut Writer,
    scope: &mut Scope,
    state: &StateSchema,
    depth: usize,
) -> Result<(), CodecError> {
    if depth > MAX_NESTING {
        return Err(CodecError::NestingLimit);
    }

    match plan {
        TypePlan::Void => Ok(()),
        TypePlan::VarInt => {
            writer.varint(value_to_i32(value, "VarInt")?);
            Ok(())
        }
        TypePlan::OptVarInt => {
            writer.varint(if value.is_null() {
                -1
            } else {
                value_to_i32(value, "optional VarInt")?
            });
            Ok(())
        }
        TypePlan::VarLong => {
            writer.varlong(value_to_i64(value, "VarLong")?);
            Ok(())
        }
        TypePlan::Bool => {
            writer.u8(u8::from(
                value.as_bool().ok_or_else(|| invalid("boolean", value))?,
            ));
            Ok(())
        }
        TypePlan::I8 => {
            writer.i8(value_to_i64(value, "i8")?
                .try_into()
                .map_err(|_| invalid("i8", value))?);
            Ok(())
        }
        TypePlan::U8 => {
            writer.u8(value_to_u64(value, "u8")?
                .try_into()
                .map_err(|_| invalid("u8", value))?);
            Ok(())
        }
        TypePlan::I16 => {
            writer.i16(
                value_to_i64(value, "i16")?
                    .try_into()
                    .map_err(|_| invalid("i16", value))?,
            );
            Ok(())
        }
        TypePlan::U16 => {
            writer.u16(
                value_to_u64(value, "u16")?
                    .try_into()
                    .map_err(|_| invalid("u16", value))?,
            );
            Ok(())
        }
        TypePlan::I32 => {
            writer.i32(
                value_to_i64(value, "i32")?
                    .try_into()
                    .map_err(|_| invalid("i32", value))?,
            );
            Ok(())
        }
        TypePlan::U32 => {
            writer.u32(
                value_to_u64(value, "u32")?
                    .try_into()
                    .map_err(|_| invalid("u32", value))?,
            );
            Ok(())
        }
        TypePlan::I64 => {
            writer.i64(value_to_i64(value, "i64")?);
            Ok(())
        }
        TypePlan::U64 => {
            writer.u64(value_to_u64(value, "u64")?);
            Ok(())
        }
        TypePlan::F32 => {
            writer.f32(value.as_f64().ok_or_else(|| invalid("f32", value))? as f32);
            Ok(())
        }
        TypePlan::F64 => {
            writer.f64(value.as_f64().ok_or_else(|| invalid("f64", value))?);
            Ok(())
        }
        TypePlan::String(count) => {
            let text = value.as_str().ok_or_else(|| invalid("string", value))?;
            let bytes = text.as_bytes();
            encode_count(count, bytes.len(), writer, scope, state, depth + 1)?;
            writer.write(bytes);
            Ok(())
        }
        TypePlan::Buffer(count) | TypePlan::ByteArray(count) => {
            let bytes = value_to_bytes(value)?;
            encode_count(count, bytes.len(), writer, scope, state, depth + 1)?;
            writer.write(&bytes);
            Ok(())
        }
        TypePlan::RestBuffer => {
            writer.write(&value_to_bytes(value)?);
            Ok(())
        }
        TypePlan::Uuid => {
            writer.write(&parse_uuid(value)?);
            Ok(())
        }
        TypePlan::Array { count, element } => {
            let values = value.as_array().ok_or_else(|| invalid("array", value))?;
            check_sequence_length(values.len())?;
            encode_count(count, values.len(), writer, scope, state, depth + 1)?;
            for item in values {
                encode_type(element, item, writer, scope, state, depth + 1)?;
            }
            Ok(())
        }
        TypePlan::Container(fields) => {
            let object = value
                .as_object()
                .ok_or_else(|| invalid("container", value))?;
            scope.push_object(value);
            for field in fields {
                let field_value = match &field.name {
                    Some(name) => object
                        .get(name)
                        .ok_or_else(|| CodecError::MissingField(name.clone()))?,
                    None => value,
                };
                encode_type(&field.ty, field_value, writer, scope, state, depth + 1)?;
            }
            scope.pop();
            Ok(())
        }
        TypePlan::Switch {
            compare_to,
            cases,
            default,
        } => {
            let selected = compare_to
                .as_deref()
                .and_then(|path| scope.get(path))
                .map(switch_key)
                .and_then(|key| cases.get(&key))
                .unwrap_or(default);
            encode_type(selected, value, writer, scope, state, depth + 1)
        }
        TypePlan::Mapper { base, mappings } => {
            let mapped = mappings.iter().find(|(_, mapped)| *mapped == value);
            let raw = if let Some((key, _)) = mapped {
                parse_mapper_value(key)?
            } else {
                value.clone()
            };
            encode_type(base, &raw, writer, scope, state, depth + 1)
        }
        TypePlan::Option(inner) => {
            if value.is_null() {
                writer.u8(0);
                Ok(())
            } else {
                writer.u8(1);
                encode_type(inner, value, writer, scope, state, depth + 1)
            }
        }
        TypePlan::BitFlags { base, flags } => {
            if flags.len() > 64 {
                return Err(CodecError::UnsupportedType(
                    "bitflags wider than 64 bits".into(),
                ));
            }
            let object = value
                .as_object()
                .ok_or_else(|| invalid("bitflags object", value))?;
            let mut bits = 0_u64;
            for (index, name) in flags.iter().enumerate() {
                if object.get(name).and_then(Value::as_bool).unwrap_or(false) {
                    bits |= 1_u64 << index;
                }
            }
            encode_type(base, &Value::from(bits), writer, scope, state, depth + 1)
        }
        TypePlan::BitField(fields) => encode_bitfield(fields, value, writer),
        TypePlan::AnonymousNbt => {
            let nbt = super::nbt::NbtValue::from_json_value(value)?;
            super::nbt::encode_anonymous(writer, &nbt)?;
            Ok(())
        }
        TypePlan::OptionalNbt => {
            let nbt = super::nbt::NbtValue::from_json_value(value)?;
            super::nbt::encode_optional(writer, &nbt)?;
            Ok(())
        }
        TypePlan::RegistryEntryHolder => {
            if value.is_null() {
                writer.varint(0);
            } else if let Some(tag_value) = value.get("tag") {
                let tag = value_to_i32(tag_value, "registry tag ID")?;
                let encoded = tag
                    .checked_mul(2)
                    .and_then(|raw| raw.checked_add(1))
                    .ok_or_else(|| invalid("registry tag ID", tag_value))?;
                writer.varint(encoded);
            } else {
                let id = value_to_i32(value, "registry entry ID")?;
                let encoded = id
                    .checked_mul(2)
                    .and_then(|raw| raw.checked_add(2))
                    .ok_or_else(|| invalid("registry entry ID", value))?;
                writer.varint(encoded);
            }
            Ok(())
        }
        TypePlan::RegistryEntryHolderSet => {
            if let Some(values) = value.get("values").and_then(Value::as_array) {
                check_sequence_length(values.len())?;
                writer.varint(0);
                writer.varint(i32::try_from(values.len()).map_err(|_| {
                    CodecError::SequenceTooLong {
                        actual: values.len(),
                        limit: i32::MAX as usize,
                    }
                })?);
                for item in values {
                    writer.varint(value_to_i32(item, "registry holder ID")?);
                }
                writer.varint(
                    value
                        .get("empty")
                        .map(|item| value_to_i32(item, "empty holder marker"))
                        .transpose()?
                        .unwrap_or(0),
                );
            } else if let Some(single) = value.get("single") {
                let id = value_to_i32(single, "registry holder ID")?;
                writer.varint(
                    id.checked_add(2)
                        .ok_or_else(|| invalid("registry holder ID", single))?,
                );
            } else if value.is_number() {
                let id = value_to_i32(value, "registry holder ID")?;
                writer.varint(
                    id.checked_add(2)
                        .ok_or_else(|| invalid("registry holder ID", value))?,
                );
            } else {
                writer.varint(0);
                writer.varint(1);
                writer.varint(0);
            }
            Ok(())
        }
        TypePlan::Tags => {
            let tags = value.as_array().ok_or_else(|| invalid("tag list", value))?;
            check_sequence_length(tags.len())?;
            writer.varint(
                i32::try_from(tags.len()).map_err(|_| CodecError::SequenceTooLong {
                    actual: tags.len(),
                    limit: i32::MAX as usize,
                })?,
            );
            for tag in tags {
                let name = tag
                    .get("tagName")
                    .and_then(Value::as_str)
                    .ok_or_else(|| CodecError::MissingField("tagName".into()))?;
                let name_bytes = name.as_bytes();
                check_sequence_length(name_bytes.len())?;
                writer.varint(i32::try_from(name_bytes.len()).map_err(|_| {
                    CodecError::SequenceTooLong {
                        actual: name_bytes.len(),
                        limit: i32::MAX as usize,
                    }
                })?);
                writer.write(name_bytes);
                let entries = tag
                    .get("entries")
                    .and_then(Value::as_array)
                    .ok_or_else(|| CodecError::MissingField("entries".into()))?;
                check_sequence_length(entries.len())?;
                writer.varint(i32::try_from(entries.len()).map_err(|_| {
                    CodecError::SequenceTooLong {
                        actual: entries.len(),
                        limit: i32::MAX as usize,
                    }
                })?);
                for entry in entries {
                    writer.varint(value_to_i32(entry, "tag entry ID")?);
                }
            }
            Ok(())
        }
        TypePlan::EntityMetadataLoop { end_value, element } => {
            let entries = value
                .as_array()
                .ok_or_else(|| invalid("entity metadata array", value))?;
            check_sequence_length(entries.len())?;
            for entry in entries {
                let key = entry
                    .get("key")
                    .and_then(Value::as_u64)
                    .and_then(|raw| u8::try_from(raw).ok())
                    .ok_or_else(|| invalid("entity metadata key", entry))?;
                if key == *end_value {
                    return Err(invalid(
                        "entity metadata key conflicts with terminator",
                        entry,
                    ));
                }
                writer.u8(key);
                encode_seeded_container(element, entry, writer, scope, state, depth + 1, "key")?;
            }
            writer.u8(*end_value);
            Ok(())
        }
        TypePlan::TopBitSetTerminatedArray { element } => {
            let entries = value
                .as_array()
                .ok_or_else(|| invalid("top-bit terminated array", value))?;
            check_sequence_length(entries.len())?;
            if entries.is_empty() {
                // A zero-length top-bit-terminated array has no wire bytes.
                return Ok(());
            }
            for (index, entry) in entries.iter().enumerate() {
                let slot = entry
                    .get("slot")
                    .and_then(Value::as_i64)
                    .and_then(|raw| raw.checked_add(1))
                    .and_then(|raw| u8::try_from(raw).ok())
                    .filter(|raw| *raw > 0 && *raw <= 0x7f)
                    .ok_or_else(|| invalid("top-bit array slot", entry))?;
                let mut header = slot;
                if index + 1 < entries.len() {
                    header |= 0x80;
                }
                writer.u8(header);
                encode_seeded_container(element, entry, writer, scope, state, depth + 1, "slot")?;
            }
            Ok(())
        }
        TypePlan::Reference(name) => {
            let referenced = state
                .named_type(name)
                .ok_or_else(|| CodecError::MissingTypeReference(name.clone()))?;
            encode_type(referenced, value, writer, scope, state, depth + 1)
        }
        TypePlan::Dynamic { .. } => Err(CodecError::UnsupportedType(type_name(plan))),
    }
}

fn decode_count(
    count: &CountPlan,
    reader: &mut Reader<'_>,
    scope: &mut Scope,
    state: &StateSchema,
    depth: usize,
) -> Result<usize, CodecError> {
    let value = match count {
        CountPlan::VarInt => Value::from(reader.varint()?),
        CountPlan::Fixed(value) => return Ok(*value),
        CountPlan::Path(path) => scope
            .get(path)
            .cloned()
            .ok_or_else(|| CodecError::MissingField(path.clone()))?,
        CountPlan::Type(plan) => decode_type(plan, reader, scope, state, depth + 1)?,
        CountPlan::Rest => return Ok(reader.remaining()),
    };
    let length = value_to_u64(&value, "sequence length")?;
    let length = usize::try_from(length).map_err(|_| invalid("sequence length", &value))?;
    check_sequence_length(length)?;
    Ok(length)
}

fn encode_count(
    count: &CountPlan,
    length: usize,
    writer: &mut Writer,
    scope: &mut Scope,
    state: &StateSchema,
    depth: usize,
) -> Result<(), CodecError> {
    check_sequence_length(length)?;
    match count {
        CountPlan::VarInt => {
            let encoded: i32 = length.try_into().map_err(|_| CodecError::SequenceTooLong {
                actual: length,
                limit: i32::MAX as usize,
            })?;
            writer.varint(encoded);
        }
        CountPlan::Fixed(expected) => {
            if *expected != length {
                return Err(CodecError::SequenceTooLong {
                    actual: length,
                    limit: *expected,
                });
            }
        }
        CountPlan::Path(path) => {
            let expected = scope
                .get(path)
                .ok_or_else(|| CodecError::MissingField(path.clone()))?;
            if value_to_u64(expected, "count path")? != length as u64 {
                return Err(invalid("count path length", expected));
            }
        }
        CountPlan::Type(plan) => {
            encode_type(
                plan,
                &Value::from(length as u64),
                writer,
                scope,
                state,
                depth + 1,
            )?;
        }
        CountPlan::Rest => {}
    }
    Ok(())
}

fn decode_bitfield(fields: &[BitFieldPlan], reader: &mut Reader<'_>) -> Result<Value, CodecError> {
    let total_bits: usize = fields.iter().map(|field| usize::from(field.size)).sum();
    if total_bits > 64 {
        return Err(CodecError::UnsupportedType(
            "bitfield wider than 64 bits".into(),
        ));
    }
    let byte_len = total_bits.div_ceil(8);
    let mut raw = [0_u8; 8];
    let start = 8 - byte_len;
    raw[start..].copy_from_slice(reader.read(byte_len)?);
    let bits = u64::from_be_bytes(raw);
    let mut consumed = 0_usize;
    let mut output = Map::with_capacity(fields.len());

    for field in fields {
        let size = usize::from(field.size);
        let shift = total_bits - consumed - size;
        let mask = if size == 64 {
            u64::MAX
        } else {
            (1_u64 << size) - 1
        };
        let mut value = (bits >> shift) & mask;
        if field.signed && size != 0 && size < 64 && (value & (1_u64 << (size - 1))) != 0 {
            value |= !mask;
        }
        output.insert(field.name.clone(), Value::from(value as i64));
        consumed += size;
    }
    Ok(Value::Object(output))
}

fn encode_bitfield(
    fields: &[BitFieldPlan],
    value: &Value,
    writer: &mut Writer,
) -> Result<(), CodecError> {
    let object = value
        .as_object()
        .ok_or_else(|| invalid("bitfield object", value))?;
    let total_bits: usize = fields.iter().map(|field| usize::from(field.size)).sum();
    if total_bits > 64 {
        return Err(CodecError::UnsupportedType(
            "bitfield wider than 64 bits".into(),
        ));
    }
    let mut bits = 0_u64;
    let mut consumed = 0_usize;
    for field in fields {
        let field_value = object
            .get(&field.name)
            .ok_or_else(|| CodecError::MissingField(field.name.clone()))?;
        let size = usize::from(field.size);
        let raw = value_to_i64(field_value, "bitfield member")? as u64;
        let mask = if size == 64 {
            u64::MAX
        } else {
            (1_u64 << size) - 1
        };
        let shift = total_bits - consumed - size;
        bits |= (raw & mask) << shift;
        consumed += size;
    }
    let byte_len = total_bits.div_ceil(8);
    let bytes = bits.to_be_bytes();
    writer.write(&bytes[8 - byte_len..]);
    Ok(())
}

fn merge_anonymous(target: &mut Map<String, Value>, value: &Value) {
    if let Value::Object(fields) = value {
        for (name, field) in fields {
            target.insert(name.clone(), field.clone());
        }
    }
}

fn bytes_value(bytes: &[u8]) -> Value {
    Value::Array(bytes.iter().copied().map(Value::from).collect())
}

fn value_to_bytes(value: &Value) -> Result<Vec<u8>, CodecError> {
    let values = value
        .as_array()
        .ok_or_else(|| invalid("byte array", value))?;
    values
        .iter()
        .map(|value| {
            value
                .as_u64()
                .and_then(|number| u8::try_from(number).ok())
                .ok_or_else(|| invalid("byte value", value))
        })
        .collect()
}

fn parse_uuid(value: &Value) -> Result<[u8; 16], CodecError> {
    let text = value.as_str().ok_or_else(|| invalid("UUID", value))?;
    let mut hex = String::with_capacity(32);
    for character in text.chars() {
        if character != '-' {
            hex.push(character);
        }
    }
    if hex.len() != 32 || !hex.is_ascii() {
        return Err(invalid("UUID", value));
    }
    let mut bytes = [0_u8; 16];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16)
            .map_err(|_| invalid("UUID", value))?;
    }
    Ok(bytes)
}

fn format_uuid(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(36);
    use std::fmt::Write as _;
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            hex.push('-');
        }
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn parse_mapper_value(key: &str) -> Result<Value, CodecError> {
    if let Ok(value) = key.parse::<i64>() {
        Ok(Value::from(value))
    } else {
        Ok(Value::String(key.to_owned()))
    }
}

fn switch_key(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Null => "null".into(),
        _ => value.to_string(),
    }
}

fn value_key(value: &Value) -> String {
    switch_key(value)
}

fn value_to_i64(value: &Value, context: &'static str) -> Result<i64, CodecError> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|number| i64::try_from(number).ok()))
        .ok_or_else(|| CodecError::InvalidValue {
            context,
            value: value.to_string(),
        })
}

fn value_to_i32(value: &Value, context: &'static str) -> Result<i32, CodecError> {
    value_to_i64(value, context)?
        .try_into()
        .map_err(|_| CodecError::InvalidValue {
            context,
            value: value.to_string(),
        })
}

fn value_to_u64(value: &Value, context: &'static str) -> Result<u64, CodecError> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|number| u64::try_from(number).ok()))
        .ok_or_else(|| CodecError::InvalidValue {
            context,
            value: value.to_string(),
        })
}

fn number_value(value: f64) -> Result<Value, CodecError> {
    Number::from_f64(value)
        .map(Value::Number)
        .ok_or_else(|| CodecError::InvalidValue {
            context: "finite float",
            value: value.to_string(),
        })
}

fn invalid(context: &'static str, value: &Value) -> CodecError {
    CodecError::InvalidValue {
        context,
        value: value.to_string(),
    }
}

fn check_sequence_length(length: usize) -> Result<(), CodecError> {
    if length > MAX_SEQUENCE_ITEMS {
        return Err(CodecError::SequenceTooLong {
            actual: length,
            limit: MAX_SEQUENCE_ITEMS,
        });
    }
    Ok(())
}

fn type_name(plan: &TypePlan) -> String {
    match plan {
        TypePlan::Tags => "tags".into(),
        TypePlan::AnonymousNbt => "anonymousNbt".into(),
        TypePlan::OptionalNbt => "anonOptionalNbt".into(),
        TypePlan::RegistryEntryHolder => "registryEntryHolder".into(),
        TypePlan::RegistryEntryHolderSet => "registryEntryHolderSet".into(),
        TypePlan::EntityMetadataLoop { .. } => "entityMetadataLoop".into(),
        TypePlan::TopBitSetTerminatedArray { .. } => "topBitSetTerminatedArray".into(),
        TypePlan::Dynamic { kind, .. } => kind.clone(),
        _ => "unknown".into(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{decode_packet, encode_packet};
    use crate::protocol::schema::{Direction, ProtocolSchema, ProtocolState};

    #[test]
    fn handshake_set_protocol_round_trips_exact_bytes() {
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        let state = schema
            .state(ProtocolState::Handshaking, Direction::Serverbound)
            .unwrap();
        let packet = state.packet_by_name("set_protocol").unwrap();
        let input = json!({
            "protocolVersion": 767,
            "serverHost": "localhost",
            "serverPort": 25565,
            "nextState": 2
        });

        let encoded = encode_packet(state, packet, &input).unwrap();
        let expected = [
            0xFF, 0x05, 0x09, b'l', b'o', b'c', b'a', b'l', b'h', b'o', b's', b't', 0x63, 0xDD,
            0x02,
        ];
        assert_eq!(encoded.as_slice(), &expected);

        let decoded = decode_packet(state, packet, &encoded).unwrap();
        assert_eq!(decoded, input);
    }

    #[test]
    fn entity_equipment_accepts_a_zero_byte_empty_equipment_list() {
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        let state = schema
            .state(ProtocolState::Play, Direction::Clientbound)
            .unwrap();
        let packet = state
            .packet_by_name("entity_equipment")
            .expect("entity equipment packet exists");

        // Entity ID 42 followed by an empty top-bit-terminated equipment list.
        // Vanilla can omit the empty list tail entirely.
        let decoded = decode_packet(state, packet, &[42]).unwrap();
        assert_eq!(decoded, json!({ "entityId": 42, "equipments": [] }));

        // Once a list entry starts, its item payload and terminal marker are
        // still required; only the truly empty collection gets EOF treatment.
        assert!(decode_packet(state, packet, &[42, 0x01]).is_err());
    }

    #[test]
    fn login_compression_threshold_decodes_from_real_packet_schema() {
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        let state = schema
            .state(ProtocolState::Login, Direction::Clientbound)
            .unwrap();
        let packet = state.packet_by_name("compress").unwrap();

        let decoded = decode_packet(state, packet, &[0x80, 0x01]).unwrap();
        assert_eq!(decoded, json!({ "threshold": 128 }));
    }

    #[test]
    fn registry_entry_holder_and_holder_set_round_trip_vanilla_forms() {
        use super::{decode_type, encode_type};
        use crate::protocol::schema::TypePlan;

        let state = ProtocolSchema::builtin_1_21_1().unwrap();
        let state_schema = state
            .state(ProtocolState::Play, Direction::Clientbound)
            .unwrap();
        let mut scope = super::Scope::default();

        for (wire, expected) in [
            (vec![0], Value::Null),
            (vec![0x07], json!({"tag": 3})),
            (vec![0x06], json!(2)),
        ] {
            let mut reader = crate::protocol::Reader::new(&wire);
            let decoded = decode_type(
                &TypePlan::RegistryEntryHolder,
                &mut reader,
                &mut scope,
                state_schema,
                0,
            )
            .unwrap();
            assert_eq!(decoded, expected);
            assert!(reader.is_empty());

            let mut writer = crate::protocol::Writer::new();
            encode_type(
                &TypePlan::RegistryEntryHolder,
                &expected,
                &mut writer,
                &mut scope,
                state_schema,
                0,
            )
            .unwrap();
            assert_eq!(writer.as_slice(), wire.as_slice());
        }

        for (wire, expected, canonical) in [
            (vec![5], json!({"single": 3}), vec![5]),
            (vec![0, 1, 9], json!({"single": 9}), vec![11]),
            (
                vec![0, 2, 1, 2, 0],
                json!({"values": [1, 2], "empty": 0}),
                vec![0, 2, 1, 2, 0],
            ),
        ] {
            let mut reader = crate::protocol::Reader::new(&wire);
            let decoded = decode_type(
                &TypePlan::RegistryEntryHolderSet,
                &mut reader,
                &mut scope,
                state_schema,
                0,
            )
            .unwrap();
            assert_eq!(decoded, expected);
            assert!(reader.is_empty());

            let mut writer = crate::protocol::Writer::new();
            encode_type(
                &TypePlan::RegistryEntryHolderSet,
                &expected,
                &mut writer,
                &mut scope,
                state_schema,
                0,
            )
            .unwrap();
            assert_eq!(writer.as_slice(), canonical.as_slice());

            let mut canonical_reader = crate::protocol::Reader::new(&canonical);
            let canonical_value = decode_type(
                &TypePlan::RegistryEntryHolderSet,
                &mut canonical_reader,
                &mut scope,
                state_schema,
                0,
            )
            .unwrap();
            assert_eq!(canonical_value, expected);
            assert!(canonical_reader.is_empty());
        }
    }

    #[test]
    fn entity_metadata_loop_injects_key_and_skips_its_wire_field() {
        use super::{decode_type, encode_type};
        use crate::protocol::schema::{FieldPlan, TypePlan};

        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        let state = schema
            .state(ProtocolState::Play, Direction::Clientbound)
            .unwrap();
        let plan = TypePlan::EntityMetadataLoop {
            end_value: 255,
            element: Box::new(TypePlan::Container(vec![
                FieldPlan {
                    name: Some("key".into()),
                    ty: TypePlan::U8,
                },
                FieldPlan {
                    name: Some("type".into()),
                    ty: TypePlan::VarInt,
                },
                FieldPlan {
                    name: Some("value".into()),
                    ty: TypePlan::VarInt,
                },
            ])),
        };
        let wire = [7, 2, 99, 255];
        let expected = json!([{"key": 7, "type": 2, "value": 99}]);
        let mut reader = crate::protocol::Reader::new(&wire);
        let mut scope = super::Scope::default();
        let decoded = decode_type(&plan, &mut reader, &mut scope, state, 0).unwrap();
        assert_eq!(decoded, expected);
        assert!(reader.is_empty());

        let mut writer = crate::protocol::Writer::new();
        encode_type(&plan, &expected, &mut writer, &mut scope, state, 0).unwrap();
        assert_eq!(writer.as_slice(), wire.as_slice());
    }

    #[test]
    fn top_bit_terminated_equipment_array_uses_high_bit_as_continuation_flag() {
        use super::{decode_type, encode_type};
        use crate::protocol::schema::{FieldPlan, TypePlan};

        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        let state = schema
            .state(ProtocolState::Play, Direction::Clientbound)
            .unwrap();
        let plan = TypePlan::TopBitSetTerminatedArray {
            element: Box::new(TypePlan::Container(vec![
                FieldPlan {
                    name: Some("slot".into()),
                    ty: TypePlan::I8,
                },
                FieldPlan {
                    name: Some("item".into()),
                    ty: TypePlan::VarInt,
                },
            ])),
        };

        // A single element has no continuation bit; two elements set it only
        // on the first slot header. The empty array carries no wire bytes.
        for (wire, expected) in [
            (vec![0x01, 42], json!([{"slot": 0, "item": 42}])),
            (
                vec![0x81, 42, 0x02, 43],
                json!([{"slot": 0, "item": 42}, {"slot": 1, "item": 43}]),
            ),
            (vec![], json!([])),
        ] {
            let mut reader = crate::protocol::Reader::new(&wire);
            let mut scope = super::Scope::default();
            let decoded = decode_type(&plan, &mut reader, &mut scope, state, 0).unwrap();
            assert_eq!(decoded, expected);
            assert!(reader.is_empty());

            let mut writer = crate::protocol::Writer::new();
            encode_type(&plan, &expected, &mut writer, &mut scope, state, 0).unwrap();
            assert_eq!(writer.as_slice(), wire.as_slice());
        }

        // A continuation bit without a following element is still malformed.
        let mut reader = crate::protocol::Reader::new(&[0x81, 42]);
        let mut scope = super::Scope::default();
        assert!(decode_type(&plan, &mut reader, &mut scope, state, 0).is_err());
    }

    #[test]
    fn configuration_tags_packet_round_trips_nested_registry_tags() {
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        let state = schema
            .state(ProtocolState::Configuration, Direction::Clientbound)
            .unwrap();
        let packet = state.packet_by_name("tags").unwrap();
        let input = json!({
            "tags": [
                {
                    "tagType": "minecraft:block",
                    "tags": [
                        {"tagName": "minecraft:mineable/pickaxe", "entries": [1, 2, 300]},
                        {"tagName": "minecraft:needs_stone_tool", "entries": []}
                    ]
                },
                {
                    "tagType": "minecraft:item",
                    "tags": [
                        {"tagName": "minecraft:planks", "entries": [4, 5]}
                    ]
                }
            ]
        });
        let encoded = encode_packet(state, packet, &input).unwrap();
        let decoded = decode_packet(state, packet, &encoded).unwrap();
        assert_eq!(decoded, input);
    }

    #[test]
    fn play_position_round_trips_fixed_width_numbers() {
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        let state = schema
            .state(ProtocolState::Play, Direction::Serverbound)
            .unwrap();
        let packet = state.packet_by_name("position").unwrap();
        let input = json!({
            "x": 12.5,
            "y": 64.0,
            "z": -8.25,
            "onGround": true
        });

        let encoded = encode_packet(state, packet, &input).unwrap();
        let decoded = decode_packet(state, packet, &encoded).unwrap();
        assert_eq!(decoded, input);
    }
    #[test]
    fn click_container_packet_uses_protocol_767_id_and_exact_wire_bytes() {
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        let state = schema
            .state(ProtocolState::Play, Direction::Serverbound)
            .unwrap();
        let packet = state.packet_by_name("window_click").unwrap();
        assert_eq!(packet.id, 0x0e);

        let input = json!({
            "windowId": 0,
            "stateId": 2,
            "slot": 36,
            "mouseButton": 0,
            "mode": 0,
            "changedSlots": [
                { "location": 36, "item": { "itemCount": 0 } }
            ],
            "cursorItem": {
                "itemCount": 1,
                "itemId": 1,
                "addedComponentCount": 0,
                "removedComponentCount": 0,
                "components": [],
                "removeComponents": []
            }
        });
        let encoded = encode_packet(state, packet, &input).unwrap();
        let expected_body = [
            0x00, // windowId (u8)
            0x02, // stateId (VarInt)
            0x00, 0x24, // slot (i16)
            0x00, // mouseButton (i8)
            0x00, // mode (VarInt)
            0x01, // changedSlots length (VarInt)
            0x00, 0x24, // changed slot location (i16)
            0x00, // changed slot: empty stack
            0x01, // cursor item count
            0x01, // cursor item ID (minecraft:stone)
            0x00, // added component count
            0x00, // removed component count
        ];
        assert_eq!(encoded.as_ref(), expected_body);

        let mut packet_bytes = crate::protocol::Writer::new();
        packet_bytes.varint(packet.id);
        packet_bytes.write(&encoded);
        assert_eq!(
            packet_bytes.as_slice(),
            [
                0x0e, // packet ID
                0x00, 0x02, 0x00, 0x24, 0x00, 0x00, 0x01, 0x00, 0x24, 0x00, 0x01, 0x01, 0x00, 0x00
            ]
        );

        let decoded = decode_packet(state, packet, &encoded).unwrap();
        assert_eq!(decoded, input);
    }
}
