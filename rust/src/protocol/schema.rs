//! Compile-time protocol schema planning.
//!
//! The source minecraft-data JSON is interpreted exactly once at startup.
//! Packet dispatch then uses integer/name hash tables and packet fields point
//! at compiled TypePlan nodes, avoiding JSON tree traversal on the hot path.
//!
//! The first codec milestone intentionally keeps uncommon/native node payloads
//! as Dynamic nodes. The execution layer can add support without changing the
//! version loader or packet registry.

use std::{collections::HashMap, sync::Arc};

use serde_json::{Map, Value};
use thiserror::Error;

use super::ProtocolError;

const BUILTIN_PROTOCOL: &str = include_str!("../../../mcagent/data/pc/1.21.1/protocol.json");
const BUILTIN_VERSION: &str = include_str!("../../../mcagent/data/pc/1.21.1/version.json");
const BUILTIN_OVERRIDES: &str = include_str!("../../../mcagent/data/overrides/1.21.1.json");

const STATES: [ProtocolState; 5] = [
    ProtocolState::Handshaking,
    ProtocolState::Status,
    ProtocolState::Login,
    ProtocolState::Configuration,
    ProtocolState::Play,
];

const DIRECTIONS: [Direction; 2] = [Direction::Clientbound, Direction::Serverbound];

/// Protocol schema compilation or lookup error.
#[derive(Debug, Error)]
pub enum SchemaError {
    #[error("invalid protocol JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid protocol schema: {0}")]
    Invalid(String),
    #[error("no schema registered for {state:?}/{direction:?}")]
    MissingState {
        state: ProtocolState,
        direction: Direction,
    },
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
}

/// Minecraft connection state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProtocolState {
    Handshaking,
    Status,
    Login,
    Configuration,
    Play,
}

impl ProtocolState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Handshaking => "handshaking",
            Self::Status => "status",
            Self::Login => "login",
            Self::Configuration => "configuration",
            Self::Play => "play",
        }
    }
}

/// Packet direction relative to the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Clientbound,
    Serverbound,
}

impl Direction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Clientbound => "toClient",
            Self::Serverbound => "toServer",
        }
    }
}

/// A length/count source compiled from a protocol type descriptor.
#[derive(Debug, Clone)]
pub enum CountPlan {
    VarInt,
    Fixed(usize),
    Path(String),
    Type(Box<TypePlan>),
    Rest,
}

/// Compiled bit-field member.
#[derive(Debug, Clone)]
pub struct BitFieldPlan {
    pub name: String,
    pub size: u8,
    pub signed: bool,
}

/// Compiled protocol type node.
///
/// Nodes are immutable and shared by Arc-backed packet definitions. Aliases
/// are resolved while compiling, not for every field decode.
#[derive(Debug, Clone)]
pub enum TypePlan {
    Void,
    VarInt,
    VarLong,
    OptVarInt,
    Bool,
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
    String(CountPlan),
    Buffer(CountPlan),
    ByteArray(CountPlan),
    RestBuffer,
    Uuid,
    Array {
        count: CountPlan,
        element: Box<TypePlan>,
    },
    Container(Vec<FieldPlan>),
    Switch {
        compare_to: Option<String>,
        cases: HashMap<String, TypePlan>,
        default: Box<TypePlan>,
    },
    Mapper {
        base: Box<TypePlan>,
        mappings: HashMap<String, Value>,
    },
    Option(Box<TypePlan>),
    BitFlags {
        base: Box<TypePlan>,
        flags: Vec<String>,
    },
    BitField(Vec<BitFieldPlan>),
    Tags,
    AnonymousNbt,
    OptionalNbt,
    RegistryEntryHolder,
    RegistryEntryHolderSet,
    EntityMetadataLoop {
        end_value: u8,
        element: Box<TypePlan>,
    },
    TopBitSetTerminatedArray {
        element: Box<TypePlan>,
    },
    /// Reference to a named type in the owning StateSchema. This breaks
    /// legitimate recursive protocol types (for example Slot -> SlotComponent)
    /// without building cyclic Rust values or copying the recursive subtree.
    Reference(String),
    /// Reserved for schema features not yet implemented by the Rust executor.
    /// Keeping the original descriptor preserves forward compatibility.
    Dynamic {
        kind: String,
        args: Value,
    },
}

/// A named or anonymous field within a compiled container.
#[derive(Debug, Clone)]
pub struct FieldPlan {
    pub name: Option<String>,
    pub ty: TypePlan,
}

/// One packet, indexed both by numeric ID and symbolic name.
#[derive(Debug, Clone)]
pub struct PacketDef {
    pub id: i32,
    pub name: String,
    pub plan: TypePlan,
}

impl PacketDef {
    pub fn fields(&self) -> &[FieldPlan] {
        match &self.plan {
            TypePlan::Container(fields) => fields,
            _ => &[],
        }
    }
}

/// Compiled packet registry for one state and direction.
#[derive(Debug, Default)]
pub struct StateSchema {
    by_id: HashMap<i32, Arc<PacketDef>>,
    by_name: HashMap<String, Arc<PacketDef>>,
    named_types: HashMap<String, TypePlan>,
}

impl StateSchema {
    pub fn packet_by_id(&self, id: i32) -> Option<&PacketDef> {
        self.by_id.get(&id).map(Arc::as_ref)
    }

    pub fn packet_by_name(&self, name: &str) -> Option<&PacketDef> {
        self.by_name.get(name).map(Arc::as_ref)
    }

    pub fn packet_count(&self) -> usize {
        self.by_id.len()
    }

    /// Resolve a named type referenced by a recursive TypePlan node.
    pub fn named_type(&self, name: &str) -> Option<&TypePlan> {
        self.named_types.get(name)
    }

    pub fn packets(&self) -> impl Iterator<Item = &PacketDef> {
        self.by_id.values().map(Arc::as_ref)
    }

    fn insert(&mut self, packet: PacketDef) {
        let packet = Arc::new(packet);
        if let Some(previous) = self.by_id.insert(packet.id, Arc::clone(&packet)) {
            self.by_name.remove(&previous.name);
        }
        if let Some(previous) = self
            .by_name
            .insert(packet.name.clone(), Arc::clone(&packet))
        {
            self.by_id.remove(&previous.id);
        }
    }

    fn remove(&mut self, name: &str) {
        if let Some(packet) = self.by_name.remove(name) {
            self.by_id.remove(&packet.id);
        }
    }

    fn rename(&mut self, old: &str, new: &str) {
        let Some(packet) = self.by_name.remove(old) else {
            return;
        };
        let renamed = Arc::new(PacketDef {
            id: packet.id,
            name: new.to_owned(),
            plan: packet.plan.clone(),
        });
        self.by_id.insert(renamed.id, Arc::clone(&renamed));
        self.by_name.insert(new.to_owned(), renamed);
    }
}

/// Fully compiled protocol for a Minecraft version.
#[derive(Debug)]
pub struct ProtocolSchema {
    pub version: String,
    pub protocol_version: i32,
    states: HashMap<(ProtocolState, Direction), StateSchema>,
}

impl ProtocolSchema {
    /// Load the checked-in vanilla 1.21.1 data and its compatibility overrides.
    pub fn builtin_1_21_1() -> Result<Self, SchemaError> {
        Self::from_json(BUILTIN_PROTOCOL, BUILTIN_VERSION, BUILTIN_OVERRIDES)
    }

    /// Compile protocol, version metadata and overrides.
    ///
    /// This function is intentionally called at startup or when switching
    /// versions. No serde_json::Value is consulted by packet lookup afterwards.
    pub fn from_json(
        protocol_json: &str,
        version_json: &str,
        overrides_json: &str,
    ) -> Result<Self, SchemaError> {
        let protocol: Value = serde_json::from_str(protocol_json)?;
        let version_meta: Value = serde_json::from_str(version_json)?;
        let overrides: Value = serde_json::from_str(overrides_json)?;

        let version = version_meta
            .get("minecraftVersion")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_owned();
        let protocol_version = version_meta
            .get("version")
            .and_then(Value::as_i64)
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(0);

        let global_types = protocol
            .get("types")
            .and_then(Value::as_object)
            .ok_or_else(|| SchemaError::Invalid("missing top-level types object".into()))?;

        let mut states = HashMap::new();
        for state in STATES {
            let Some(state_block) = protocol.get(state.as_str()).and_then(Value::as_object) else {
                continue;
            };

            for direction in DIRECTIONS {
                let Some(direction_block) = state_block
                    .get(direction.as_str())
                    .and_then(Value::as_object)
                else {
                    continue;
                };

                let mut types = global_types.clone();
                if let Some(local_types) = direction_block.get("types").and_then(Value::as_object) {
                    for (name, definition) in local_types {
                        types.insert(name.clone(), definition.clone());
                    }
                }

                apply_override(&mut types, &overrides)?;
                if let Some(scoped) = overrides
                    .get(state.as_str())
                    .and_then(|v| v.get(direction.as_str()))
                {
                    apply_override(&mut types, scoped)?;
                }

                let mut state_schema = build_state_schema(&types)?;

                apply_packet_overrides(&mut state_schema, &types, &overrides)?;
                if let Some(scoped) = overrides
                    .get(state.as_str())
                    .and_then(|v| v.get(direction.as_str()))
                {
                    apply_packet_overrides(&mut state_schema, &types, scoped)?;
                }

                states.insert((state, direction), state_schema);
            }
        }

        Ok(Self {
            version,
            protocol_version,
            states,
        })
    }

    pub fn state(
        &self,
        state: ProtocolState,
        direction: Direction,
    ) -> Result<&StateSchema, SchemaError> {
        self.states
            .get(&(state, direction))
            .ok_or(SchemaError::MissingState { state, direction })
    }

    pub fn packet_name(&self, state: ProtocolState, direction: Direction, id: i32) -> Option<&str> {
        self.states
            .get(&(state, direction))?
            .packet_by_id(id)
            .map(|packet| packet.name.as_str())
    }
}

fn build_state_schema(types: &Map<String, Value>) -> Result<StateSchema, SchemaError> {
    let packet_definition = types
        .get("packet")
        .ok_or_else(|| SchemaError::Invalid("missing packet definition".into()))?;
    let packet_fields = container_descriptor(packet_definition)
        .ok_or_else(|| SchemaError::Invalid("packet definition is not a container".into()))?;

    let name_type = field_type(packet_fields, "name")
        .ok_or_else(|| SchemaError::Invalid("packet container has no name field".into()))?;
    let params_type = field_type(packet_fields, "params")
        .ok_or_else(|| SchemaError::Invalid("packet container has no params field".into()))?;

    let mappings = mapper_mappings(name_type)
        .ok_or_else(|| SchemaError::Invalid("packet name field is not a mapper".into()))?;
    let cases = switch_cases(params_type)
        .ok_or_else(|| SchemaError::Invalid("packet params field is not a switch".into()))?;

    let mut state = StateSchema::default();
    for (raw_id, packet_name_value) in mappings {
        let Some(packet_name) = packet_name_value.as_str() else {
            continue;
        };
        let id = parse_mapping_id(raw_id)?;
        let packet_type = cases
            .get(packet_name)
            .and_then(Value::as_str)
            .unwrap_or("void");
        let plan = compile_type(&Value::String(packet_type.to_owned()), types, 0)?;

        state.insert(PacketDef {
            id,
            name: packet_name.to_owned(),
            plan,
        });
    }

    // Only materialize named types actually referenced recursively by packet
    // plans. This keeps startup and memory costs proportional to used types
    // instead of compiling every definition independently for every state.
    let mut pending = Vec::new();
    for packet in state.packets() {
        collect_type_references(&packet.plan, &mut pending);
    }
    while let Some(name) = pending.pop() {
        if state.named_types.contains_key(&name) {
            continue;
        }
        if !types.contains_key(&name) {
            continue;
        }
        let plan = compile_type(&Value::String(name.clone()), types, 0)?;
        collect_type_references(&plan, &mut pending);
        state.named_types.insert(name, plan);
    }
    Ok(state)
}

fn collect_type_references(plan: &TypePlan, out: &mut Vec<String>) {
    match plan {
        TypePlan::Reference(name) => out.push(name.clone()),
        TypePlan::Array { count, element } => {
            collect_count_references(count, out);
            collect_type_references(element, out);
        }
        TypePlan::Container(fields) => {
            for field in fields {
                collect_type_references(&field.ty, out);
            }
        }
        TypePlan::Switch { cases, default, .. } => {
            for case in cases.values() {
                collect_type_references(case, out);
            }
            collect_type_references(default, out);
        }
        TypePlan::Mapper { base, .. }
        | TypePlan::Option(base)
        | TypePlan::BitFlags { base, .. } => collect_type_references(base, out),
        TypePlan::String(count) | TypePlan::Buffer(count) | TypePlan::ByteArray(count) => {
            collect_count_references(count, out)
        }
        TypePlan::EntityMetadataLoop { element, .. }
        | TypePlan::TopBitSetTerminatedArray { element } => {
            collect_type_references(element, out);
        }
        _ => {}
    }
}

fn collect_count_references(count: &CountPlan, out: &mut Vec<String>) {
    if let CountPlan::Type(plan) = count {
        collect_type_references(plan, out);
    }
}

fn container_descriptor(definition: &Value) -> Option<&Vec<Value>> {
    let parts = definition.as_array()?;
    if parts.first()?.as_str()? != "container" {
        return None;
    }
    parts.get(1)?.as_array()
}

fn field_type<'a>(fields: &'a [Value], name: &str) -> Option<&'a Value> {
    fields
        .iter()
        .find(|field| field.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|field| field.get("type"))
}

fn mapper_mappings(node: &Value) -> Option<&Map<String, Value>> {
    let parts = node.as_array()?;
    if parts.first()?.as_str()? != "mapper" {
        return None;
    }
    parts.get(1)?.get("mappings")?.as_object()
}

fn switch_cases(node: &Value) -> Option<&Map<String, Value>> {
    let parts = node.as_array()?;
    if parts.first()?.as_str()? != "switch" {
        return None;
    }
    parts.get(1)?.get("fields")?.as_object()
}

fn parse_mapping_id(raw: &str) -> Result<i32, SchemaError> {
    let parsed = if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        i64::from_str_radix(hex, 16).ok()
    } else {
        raw.parse::<i64>().ok()
    };
    parsed
        .and_then(|value| i32::try_from(value).ok())
        .ok_or_else(|| SchemaError::Invalid(format!("invalid packet ID mapping {raw:?}")))
}

fn compile_type(
    descriptor: &Value,
    definitions: &Map<String, Value>,
    depth: usize,
) -> Result<TypePlan, SchemaError> {
    let mut alias_stack = Vec::with_capacity(16);
    compile_type_inner(descriptor, definitions, depth, &mut alias_stack)
}

fn compile_type_inner(
    descriptor: &Value,
    definitions: &Map<String, Value>,
    depth: usize,
    alias_stack: &mut Vec<String>,
) -> Result<TypePlan, SchemaError> {
    if depth > 256 {
        return Err(SchemaError::Invalid(format!(
            "schema nesting exceeds 256 near {descriptor}"
        )));
    }

    if let Some(name) = descriptor.as_str() {
        if let Some(primitive) = compile_primitive(name) {
            return Ok(primitive);
        }
        if is_structural(name) {
            return compile_structural(name, &Value::Null, definitions, depth + 1, alias_stack);
        }
        if let Some(definition) = definitions.get(name) {
            if definition.as_str() == Some("native") {
                return Ok(TypePlan::Dynamic {
                    kind: name.to_owned(),
                    args: Value::Null,
                });
            }
            if alias_stack.iter().any(|item| item == name) {
                return Ok(TypePlan::Reference(name.to_owned()));
            }
            alias_stack.push(name.to_owned());
            let result = compile_type_inner(definition, definitions, depth + 1, alias_stack);
            alias_stack.pop();
            return result;
        }
        return Ok(TypePlan::Dynamic {
            kind: name.to_owned(),
            args: Value::Null,
        });
    }

    let Some(parts) = descriptor.as_array() else {
        return Err(SchemaError::Invalid(format!(
            "unsupported type descriptor {descriptor}"
        )));
    };
    if parts.is_empty() || parts.len() > 2 {
        return Err(SchemaError::Invalid(format!(
            "invalid type descriptor {descriptor}"
        )));
    }
    let kind = parts[0]
        .as_str()
        .ok_or_else(|| SchemaError::Invalid(format!("type kind is not a string: {descriptor}")))?;
    let args = parts.get(1).unwrap_or(&Value::Null);

    if let Some(primitive) = compile_primitive(kind) {
        return Ok(primitive);
    }
    if !is_structural(kind) {
        if let Some(definition) = definitions.get(kind) {
            if definition.as_str() == Some("native") {
                return Ok(TypePlan::Dynamic {
                    kind: kind.to_owned(),
                    args: args.clone(),
                });
            }
            if alias_stack.iter().any(|item| item == kind) {
                return Ok(TypePlan::Reference(kind.to_owned()));
            }
            alias_stack.push(kind.to_owned());
            let result = compile_type_inner(definition, definitions, depth + 1, alias_stack);
            alias_stack.pop();
            return result;
        }
        return Ok(TypePlan::Dynamic {
            kind: kind.to_owned(),
            args: args.clone(),
        });
    }

    compile_structural(kind, args, definitions, depth + 1, alias_stack)
}

fn compile_primitive(kind: &str) -> Option<TypePlan> {
    Some(match kind {
        "i8" => TypePlan::I8,
        "u8" => TypePlan::U8,
        "i16" => TypePlan::I16,
        "u16" => TypePlan::U16,
        "i32" => TypePlan::I32,
        "u32" => TypePlan::U32,
        "i64" => TypePlan::I64,
        "u64" => TypePlan::U64,
        "f32" => TypePlan::F32,
        "f64" => TypePlan::F64,
        _ => return None,
    })
}

fn is_structural(kind: &str) -> bool {
    matches!(
        kind,
        "varint"
            | "varlong"
            | "optvarint"
            | "bool"
            | "string"
            | "pstring"
            | "buffer"
            | "restBuffer"
            | "ByteArray"
            | "UUID"
            | "void"
            | "array"
            | "container"
            | "switch"
            | "mapper"
            | "option"
            | "bitflags"
            | "bitfield"
            | "tags"
            | "entityMetadataLoop"
            | "topBitSetTerminatedArray"
            | "anonymousNbt"
            | "anonOptionalNbt"
            | "registryEntryHolder"
            | "registryEntryHolderSet"
            | "native"
    )
}

fn compile_structural(
    kind: &str,
    args: &Value,
    definitions: &Map<String, Value>,
    depth: usize,
    alias_stack: &mut Vec<String>,
) -> Result<TypePlan, SchemaError> {
    let dynamic = || TypePlan::Dynamic {
        kind: kind.to_owned(),
        args: args.clone(),
    };

    Ok(match kind {
        "void" => TypePlan::Void,
        "varint" => TypePlan::VarInt,
        "varlong" => TypePlan::VarLong,
        "optvarint" => TypePlan::OptVarInt,
        "bool" => TypePlan::Bool,
        "string" | "pstring" => TypePlan::String(compile_count(
            args,
            definitions,
            depth + 1,
            true,
            alias_stack,
        )?),
        "buffer" => TypePlan::Buffer(compile_count(
            args,
            definitions,
            depth + 1,
            false,
            alias_stack,
        )?),
        "ByteArray" => TypePlan::ByteArray(compile_count(
            args,
            definitions,
            depth + 1,
            true,
            alias_stack,
        )?),
        "restBuffer" => TypePlan::RestBuffer,
        "UUID" => TypePlan::Uuid,
        "array" => {
            let element = args
                .get("type")
                .cloned()
                .unwrap_or_else(|| Value::String("u8".into()));
            TypePlan::Array {
                count: compile_count(args, definitions, depth + 1, true, alias_stack)?,
                element: Box::new(compile_type_inner(
                    &element,
                    definitions,
                    depth + 1,
                    alias_stack,
                )?),
            }
        }
        "container" => {
            let fields = args.as_array().cloned().unwrap_or_default();
            let mut compiled = Vec::with_capacity(fields.len());
            for field in fields {
                let name = field.get("name").and_then(Value::as_str).map(str::to_owned);
                let field_type = field.get("type").ok_or_else(|| {
                    SchemaError::Invalid(format!("container field lacks type: {field}"))
                })?;
                compiled.push(FieldPlan {
                    name,
                    ty: compile_type_inner(field_type, definitions, depth + 1, alias_stack)?,
                });
            }
            TypePlan::Container(compiled)
        }
        "switch" => {
            let compare_to = args
                .get("compareTo")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let mut cases = HashMap::new();
            if let Some(fields) = args.get("fields").and_then(Value::as_object) {
                for (name, descriptor) in fields {
                    cases.insert(
                        name.clone(),
                        compile_type_inner(descriptor, definitions, depth + 1, alias_stack)?,
                    );
                }
            }
            let default = args
                .get("default")
                .map(|v| compile_type_inner(v, definitions, depth + 1, alias_stack))
                .transpose()?
                .unwrap_or(TypePlan::Void);
            TypePlan::Switch {
                compare_to,
                cases,
                default: Box::new(default),
            }
        }
        "mapper" => {
            let base = args
                .get("type")
                .cloned()
                .unwrap_or_else(|| Value::String("varint".into()));
            let mut mappings = HashMap::new();
            if let Some(raw) = args.get("mappings").and_then(Value::as_object) {
                for (id, value) in raw {
                    let key = parse_mapping_id(id)
                        .map(|number| number.to_string())
                        .unwrap_or_else(|_| id.clone());
                    mappings.insert(key, value.clone());
                }
            }
            TypePlan::Mapper {
                base: Box::new(compile_type_inner(
                    &base,
                    definitions,
                    depth + 1,
                    alias_stack,
                )?),
                mappings,
            }
        }
        "option" => TypePlan::Option(Box::new(compile_type_inner(
            args,
            definitions,
            depth + 1,
            alias_stack,
        )?)),
        "bitflags" => {
            let base = args
                .get("type")
                .cloned()
                .unwrap_or_else(|| Value::String("u8".into()));
            let flags = args
                .get("flags")
                .and_then(Value::as_array)
                .map(|flags| {
                    flags
                        .iter()
                        .filter_map(|flag| {
                            flag.as_str()
                                .or_else(|| flag.get("name").and_then(Value::as_str))
                                .map(str::to_owned)
                        })
                        .collect()
                })
                .unwrap_or_default();
            TypePlan::BitFlags {
                base: Box::new(compile_type_inner(
                    &base,
                    definitions,
                    depth + 1,
                    alias_stack,
                )?),
                flags,
            }
        }
        "tags" => TypePlan::Tags,
        "bitfield" => {
            let mut compiled = Vec::new();
            if let Some(fields) = args.as_array() {
                for field in fields {
                    let Some(name) = field.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let size = field
                        .get("size")
                        .and_then(Value::as_u64)
                        .and_then(|v| u8::try_from(v).ok())
                        .ok_or_else(|| {
                            SchemaError::Invalid(format!("invalid bitfield size: {field}"))
                        })?;
                    compiled.push(BitFieldPlan {
                        name: name.to_owned(),
                        size,
                        signed: field.get("signed").and_then(Value::as_bool).unwrap_or(true),
                    });
                }
            }
            TypePlan::BitField(compiled)
        }
        "anonymousNbt" => TypePlan::AnonymousNbt,
        "anonOptionalNbt" => TypePlan::OptionalNbt,
        "registryEntryHolder" => TypePlan::RegistryEntryHolder,
        "registryEntryHolderSet" => TypePlan::RegistryEntryHolderSet,
        "entityMetadataLoop" => {
            let inner = args
                .get("type")
                .cloned()
                .unwrap_or(Value::String("void".into()));
            let end_value = args
                .get("endVal")
                .and_then(Value::as_u64)
                .and_then(|v| u8::try_from(v).ok())
                .unwrap_or(255);
            TypePlan::EntityMetadataLoop {
                end_value,
                element: Box::new(compile_type_inner(
                    &inner,
                    definitions,
                    depth + 1,
                    alias_stack,
                )?),
            }
        }
        "topBitSetTerminatedArray" => {
            let inner = args
                .get("type")
                .cloned()
                .unwrap_or(Value::String("void".into()));
            TypePlan::TopBitSetTerminatedArray {
                element: Box::new(compile_type_inner(
                    &inner,
                    definitions,
                    depth + 1,
                    alias_stack,
                )?),
            }
        }
        "native" => dynamic(),
        _ => dynamic(),
    })
}

fn compile_count(
    args: &Value,
    definitions: &Map<String, Value>,
    depth: usize,
    default_varint: bool,
    alias_stack: &mut Vec<String>,
) -> Result<CountPlan, SchemaError> {
    if let Some(count) = args.get("count") {
        if let Some(length) = count.as_u64().and_then(|v| usize::try_from(v).ok()) {
            return Ok(CountPlan::Fixed(length));
        }
        if let Some(path) = count.as_str() {
            return Ok(CountPlan::Path(path.to_owned()));
        }
        return Err(SchemaError::Invalid(format!(
            "invalid count descriptor: {count}"
        )));
    }
    if let Some(count_type) = args.get("countType") {
        return Ok(CountPlan::Type(Box::new(compile_type_inner(
            count_type,
            definitions,
            depth + 1,
            alias_stack,
        )?)));
    }
    if default_varint {
        Ok(CountPlan::VarInt)
    } else {
        Ok(CountPlan::Rest)
    }
}

fn apply_override(
    types: &mut Map<String, Value>,
    override_value: &Value,
) -> Result<(), SchemaError> {
    if let Some(extra_types) = override_value.get("types").and_then(Value::as_object) {
        for (name, definition) in extra_types {
            types.insert(name.clone(), definition.clone());
        }
    }

    if let Some(specs) = override_value
        .get("replace_types")
        .and_then(Value::as_array)
    {
        for spec in specs {
            let find = spec
                .get("find")
                .and_then(Value::as_str)
                .ok_or_else(|| SchemaError::Invalid("replace_types.find must be string".into()))?;
            let replacement = spec
                .get("with")
                .cloned()
                .ok_or_else(|| SchemaError::Invalid("replace_types.with is required".into()))?;
            let names = override_names(spec, types);
            for name in names {
                if let Some(definition) = types.get_mut(&name) {
                    replace_string_nodes(definition, find, &replacement);
                }
            }
        }
    }

    if let Some(specs) = override_value
        .get("patch_mappers")
        .and_then(Value::as_array)
    {
        for spec in specs {
            let dropped: Vec<String> = spec
                .get("drop")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let shift = spec.get("shift");
            let min = shift.and_then(|v| v.get("min")).and_then(Value::as_i64);
            let by = shift.and_then(|v| v.get("by")).and_then(Value::as_i64);
            let names = override_names(spec, types);
            for name in names {
                if let Some(definition) = types.get_mut(&name) {
                    patch_mapper_nodes(definition, &dropped, min, by)?;
                }
            }
        }
    }

    if let Some(fields) = override_value.get("fields").and_then(Value::as_object) {
        for (name, definition) in fields {
            types.insert(
                name.clone(),
                Value::Array(vec![Value::String("container".into()), definition.clone()]),
            );
        }
    }

    Ok(())
}

fn override_names(spec: &Value, types: &Map<String, Value>) -> Vec<String> {
    spec.get("in")
        .and_then(Value::as_array)
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_else(|| types.keys().cloned().collect())
}

fn replace_string_nodes(node: &mut Value, find: &str, replacement: &Value) {
    match node {
        Value::String(value) if value == find => *node = replacement.clone(),
        Value::Array(values) => {
            for value in values {
                replace_string_nodes(value, find, replacement);
            }
        }
        Value::Object(values) => {
            for value in values.values_mut() {
                replace_string_nodes(value, find, replacement);
            }
        }
        _ => {}
    }
}

fn patch_mapper_nodes(
    node: &mut Value,
    dropped: &[String],
    shift_min: Option<i64>,
    shift_by: Option<i64>,
) -> Result<(), SchemaError> {
    match node {
        Value::Array(values) => {
            for value in values {
                patch_mapper_nodes(value, dropped, shift_min, shift_by)?;
            }
        }
        Value::Object(values) => {
            for (key, value) in values.iter_mut() {
                if key == "mappings" {
                    let Some(mappings) = value.as_object_mut() else {
                        continue;
                    };
                    let mut rewritten = Map::new();
                    for (raw_id, mapped_name) in mappings.iter() {
                        if mapped_name
                            .as_str()
                            .is_some_and(|name| dropped.iter().any(|drop| drop == name))
                        {
                            continue;
                        }
                        let mut id = parse_mapping_id(raw_id)? as i64;
                        if let (Some(min), Some(by)) = (shift_min, shift_by)
                            && id >= min
                        {
                            id = id.checked_add(by).ok_or_else(|| {
                                SchemaError::Invalid("mapper ID shift overflow".into())
                            })?;
                        }
                        rewritten.insert(id.to_string(), mapped_name.clone());
                    }
                    *mappings = rewritten;
                } else {
                    patch_mapper_nodes(value, dropped, shift_min, shift_by)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn apply_packet_overrides(
    schema: &mut StateSchema,
    types: &Map<String, Value>,
    override_value: &Value,
) -> Result<(), SchemaError> {
    if let Some(rename) = override_value.get("rename").and_then(Value::as_object) {
        for (old, new) in rename {
            if let Some(new_name) = new.as_str() {
                schema.rename(old, new_name);
            }
        }
    }
    if let Some(remove) = override_value.get("remove").and_then(Value::as_array) {
        for name in remove.iter().filter_map(Value::as_str) {
            schema.remove(name);
        }
    }
    if let Some(packets) = override_value.get("packets").and_then(Value::as_object) {
        for (raw_id, packet) in packets {
            let id = parse_mapping_id(raw_id)?;
            let name = packet.get("name").and_then(Value::as_str).ok_or_else(|| {
                SchemaError::Invalid(format!("injected packet lacks name: {packet}"))
            })?;
            let plan = if let Some(fields) = packet.get("fields") {
                compile_type(
                    &Value::Array(vec![Value::String("container".into()), fields.clone()]),
                    types,
                    0,
                )?
            } else if let Some(type_name) = packet.get("type").and_then(Value::as_str) {
                compile_type(&Value::String(type_name.to_owned()), types, 0)?
            } else {
                TypePlan::Void
            };
            schema.insert(PacketDef {
                id,
                name: name.to_owned(),
                plan,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Direction, ProtocolSchema, ProtocolState, TypePlan};

    #[test]
    fn compiles_all_five_states_and_protocol_version() {
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        assert_eq!(schema.version, "1.21.1");
        assert_eq!(schema.protocol_version, 767);

        for state in [
            ProtocolState::Handshaking,
            ProtocolState::Status,
            ProtocolState::Login,
            ProtocolState::Configuration,
            ProtocolState::Play,
        ] {
            for direction in [Direction::Clientbound, Direction::Serverbound] {
                assert!(
                    schema.state(state, direction).is_ok(),
                    "{state:?}/{direction:?}"
                );
            }
        }
    }

    #[test]
    fn packet_ids_and_names_match_protocol_767() {
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();

        let handshake = schema
            .state(ProtocolState::Handshaking, Direction::Serverbound)
            .unwrap();
        assert_eq!(handshake.packet_by_id(0).unwrap().name, "set_protocol");
        assert_eq!(handshake.packet_by_name("set_protocol").unwrap().id, 0);

        let login = schema
            .state(ProtocolState::Login, Direction::Clientbound)
            .unwrap();
        assert_eq!(login.packet_by_id(3).unwrap().name, "compress");
        assert_eq!(login.packet_by_name("compress").unwrap().id, 3);

        let play_client = schema
            .state(ProtocolState::Play, Direction::Clientbound)
            .unwrap();
        assert_eq!(play_client.packet_by_id(0x26).unwrap().name, "keep_alive");
        assert_eq!(play_client.packet_by_id(0x2B).unwrap().name, "login");

        let play_server = schema
            .state(ProtocolState::Play, Direction::Serverbound)
            .unwrap();
        assert_eq!(play_server.packet_by_id(0x0E).unwrap().name, "window_click");
        assert_eq!(play_server.packet_by_id(0x1A).unwrap().name, "position");
    }

    #[test]
    fn high_frequency_packet_types_are_compiled_to_typed_nodes() {
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();

        let set_protocol = schema
            .state(ProtocolState::Handshaking, Direction::Serverbound)
            .unwrap()
            .packet_by_name("set_protocol")
            .unwrap();
        assert_eq!(set_protocol.fields().len(), 4);
        assert!(matches!(&set_protocol.fields()[0].ty, TypePlan::VarInt));
        assert!(matches!(&set_protocol.fields()[1].ty, TypePlan::String(_)));
        assert!(matches!(&set_protocol.fields()[2].ty, TypePlan::U16));

        let compress = schema
            .state(ProtocolState::Login, Direction::Clientbound)
            .unwrap()
            .packet_by_name("compress")
            .unwrap();
        assert!(matches!(&compress.fields()[0].ty, TypePlan::VarInt));
    }

    fn has_named_reference(plan: &TypePlan, wanted: &str) -> bool {
        match plan {
            TypePlan::Reference(name) => name == wanted,
            TypePlan::Array { element, .. }
            | TypePlan::EntityMetadataLoop { element, .. }
            | TypePlan::TopBitSetTerminatedArray { element } => {
                has_named_reference(element, wanted)
            }
            TypePlan::Container(fields) => fields
                .iter()
                .any(|field| has_named_reference(&field.ty, wanted)),
            TypePlan::Switch { cases, default, .. } => {
                cases.values().any(|case| has_named_reference(case, wanted))
                    || has_named_reference(default, wanted)
            }
            TypePlan::Mapper { base, .. }
            | TypePlan::Option(base)
            | TypePlan::BitFlags { base, .. } => has_named_reference(base, wanted),
            _ => false,
        }
    }

    #[test]
    fn recursive_item_slot_types_compile_to_named_references() {
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();
        let play_client = schema
            .state(ProtocolState::Play, Direction::Clientbound)
            .unwrap();
        let window_items = play_client.packet_by_name("window_items").unwrap();

        // Slot -> SlotComponent -> food.usingConvertsTo -> Slot is a real
        // recursive edge in the 1.21.1 protocol type graph.
        assert!(has_named_reference(&window_items.plan, "Slot"));
        assert!(matches!(
            play_client.named_type("Slot"),
            Some(TypePlan::Container(_))
        ));
    }

    #[test]
    fn version_override_rewrites_anonymous_nbt_and_recipe_mapper() {
        let schema = ProtocolSchema::builtin_1_21_1().unwrap();

        let tile_entity_data = schema
            .state(ProtocolState::Play, Direction::Clientbound)
            .unwrap()
            .packet_by_name("tile_entity_data")
            .unwrap();
        let TypePlan::Container(fields) = &tile_entity_data.plan else {
            panic!("tile entity packet should compile as a container");
        };
        assert!(
            fields
                .iter()
                .any(|field| matches!(&field.ty, TypePlan::AnonymousNbt)),
            "the vanilla 1.21.1 override must keep the root tag anonymous"
        );

        let recipes = schema
            .state(ProtocolState::Play, Direction::Clientbound)
            .unwrap()
            .packet_by_name("declare_recipes")
            .unwrap();
        assert!(
            recipes
                .fields()
                .iter()
                .any(|field| !matches!(&field.ty, TypePlan::Dynamic { .. }))
        );
    }
}
