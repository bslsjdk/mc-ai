use serde_json::Value;
use thiserror::Error;

use super::state::{BlockPosition, WorldError, WorldState};
use crate::protocol::chunk::ChunkDecodeError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DimensionInfo {
    pub id: i32,
    pub name: String,
    pub min_y: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldUpdate {
    Ignored,
    DimensionChanged { dimension_id: i32 },
    ChunkLoaded { x: i32, z: i32 },
    ChunkUnloaded { x: i32, z: i32, existed: bool },
    BlockChanged { position: BlockPosition, applied: bool },
    SectionBlocksChanged { records: usize, applied: usize },
}

#[derive(Debug, Error)]
pub enum ClientWorldError {
    #[error("packet is missing required field {0}")]
    MissingField(&'static str),
    #[error("packet field {field} has invalid value {value}")]
    InvalidField { field: &'static str, value: String },
    #[error("dimension registry has no entry with ID {0}")]
    UnknownDimension(i32),
    #[error("dimension registry entry {0} has no min_y or height")]
    MissingDimensionGeometry(String),
    #[error("arithmetic overflow while applying coordinates")]
    CoordinateOverflow,
    #[error(transparent)]
    World(#[from] WorldError),
    #[error(transparent)]
    Chunk(#[from] ChunkDecodeError),
}

#[derive(Debug, Default)]
pub struct ClientWorld {
    dimensions: Vec<Option<DimensionInfo>>,
    dimension: Option<DimensionInfo>,
    world: Option<WorldState>,
}

impl ClientWorld {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn apply_registry_packet(&mut self, data: &Value) -> Result<bool, ClientWorldError> {
        if field_str(data, "id")? != "minecraft:dimension_type" {
            return Ok(false);
        }
        let entries = data
            .get("entries")
            .and_then(Value::as_array)
            .ok_or(ClientWorldError::MissingField("entries"))?;
        let mut dimensions = Vec::with_capacity(entries.len());

        for (index, entry) in entries.iter().enumerate() {
            let name = field_str(entry, "key")?.to_owned();
            let id = i32::try_from(index).map_err(|_| ClientWorldError::InvalidField {
                field: "entries",
                value: index.to_string(),
            })?;
            let info = match entry.get("value") {
                None | Some(Value::Null) => None,
                Some(value) => {
                    let min_y = nbt_i32(value.get("min_y"))
                        .ok_or_else(|| ClientWorldError::MissingDimensionGeometry(name.clone()))?;
                    let height = nbt_i32(value.get("height"))
                        .ok_or_else(|| ClientWorldError::MissingDimensionGeometry(name.clone()))?;
                    if height <= 0 || height % 16 != 0 || min_y.rem_euclid(16) != 0 {
                        return Err(ClientWorldError::InvalidField {
                            field: "dimension geometry",
                            value: format!("{name}: min_y={min_y}, height={height}"),
                        });
                    }
                    Some(DimensionInfo { id, name, min_y, height })
                }
            };
            dimensions.push(info);
        }

        self.dimensions = dimensions;
        if let Some(active) = self.dimension.as_ref() {
            let refreshed = self.dimensions
                .get(active.id as usize)
                .and_then(Option::as_ref)
                .cloned()
                .ok_or(ClientWorldError::UnknownDimension(active.id))?;
            if refreshed != *active {
                self.world = Some(WorldState::new(refreshed.min_y, refreshed.height)?);
                self.dimension = Some(refreshed);
            }
        }
        Ok(true)
    }

    pub fn apply_play_packet(
        &mut self,
        name: &str,
        data: &Value,
    ) -> Result<WorldUpdate, ClientWorldError> {
        match name {
            "login" | "respawn" => {
                let spawn = data.get("worldState")
                    .ok_or(ClientWorldError::MissingField("worldState"))?;
                let dimension_id = field_i32(spawn, "dimension")?;
                let dimension = self.dimensions
                    .get(dimension_id as usize)
                    .and_then(Option::as_ref)
                    .cloned()
                    .ok_or(ClientWorldError::UnknownDimension(dimension_id))?;
                self.world = Some(WorldState::new(dimension.min_y, dimension.height)?);
                self.dimension = Some(dimension);
                Ok(WorldUpdate::DimensionChanged { dimension_id })
            }
            "map_chunk" => {
                let x = field_i32(data, "x")?;
                let z = field_i32(data, "z")?;
                let bytes = field_bytes(data, "chunkData")?;
                let world = self.world.as_mut()
                    .ok_or(ClientWorldError::MissingField("Join Game before map_chunk"))?;
                world.decode_and_insert_chunk(x, z, &bytes)?;
                Ok(WorldUpdate::ChunkLoaded { x, z })
            }
            "unload_chunk" => {
                let x = field_i32(data, "chunkX")?;
                let z = field_i32(data, "chunkZ")?;
                let world = self.world.as_mut()
                    .ok_or(ClientWorldError::MissingField("Join Game before unload_chunk"))?;
                let existed = world.unload_chunk(x, z);
                Ok(WorldUpdate::ChunkUnloaded { x, z, existed })
            }
            "block_change" => {
                let position = parse_position(data.get("location")
                    .ok_or(ClientWorldError::MissingField("location"))?)?;
                let state_id = field_i32(data, "type")?;
                let world = self.world.as_mut()
                    .ok_or(ClientWorldError::MissingField("Join Game before block_change"))?;
                let applied = world.apply_block_update(position, state_id)?;
                Ok(WorldUpdate::BlockChanged { position, applied })
            }
            "multi_block_change" => self.apply_section_block_updates(data),
            _ => Ok(WorldUpdate::Ignored),
        }
    }

    pub fn dimension(&self) -> Option<&DimensionInfo> {
        self.dimension.as_ref()
    }

    pub fn world(&self) -> Option<&WorldState> {
        self.world.as_ref()
    }

    pub fn world_mut(&mut self) -> Option<&mut WorldState> {
        self.world.as_mut()
    }

    pub fn dimension_count(&self) -> usize {
        self.dimensions.iter().filter(|entry| entry.is_some()).count()
    }

    pub fn block_state(&self, position: BlockPosition) -> Result<Option<i32>, ClientWorldError> {
        match self.world.as_ref() {
            Some(world) => Ok(world.block_state(position)?),
            None => Ok(None),
        }
    }

    fn apply_section_block_updates(
        &mut self,
        data: &Value,
    ) -> Result<WorldUpdate, ClientWorldError> {
        let coordinates = data.get("chunkCoordinates")
            .ok_or(ClientWorldError::MissingField("chunkCoordinates"))?;
        let chunk_x = field_i32(coordinates, "x")?;
        let chunk_z = field_i32(coordinates, "z")?;
        let section_y = field_i32(coordinates, "y")?;
        let records = data.get("records").and_then(Value::as_array)
            .ok_or(ClientWorldError::MissingField("records"))?;
        let world = self.world.as_mut()
            .ok_or(ClientWorldError::MissingField("Join Game before multi_block_change"))?;

        let chunk_base_x = chunk_x.checked_mul(16)
            .ok_or(ClientWorldError::CoordinateOverflow)?;
        let chunk_base_z = chunk_z.checked_mul(16)
            .ok_or(ClientWorldError::CoordinateOverflow)?;
        let section_base_y = section_y.checked_mul(16)
            .ok_or(ClientWorldError::CoordinateOverflow)?;

        let mut applied = 0;
        for record in records {
            let raw = record.as_u64().and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| ClientWorldError::InvalidField {
                    field: "records",
                    value: record.to_string(),
                })?;
            let state_id = i32::try_from(raw >> 12)
                .map_err(|_| ClientWorldError::InvalidField {
                    field: "record state ID",
                    value: (raw >> 12).to_string(),
                })?;
            let local = raw & 0x0fff;
            let local_x = ((local >> 8) & 0x0f) as i32;
            let local_z = ((local >> 4) & 0x0f) as i32;
            let local_y = (local & 0x0f) as i32;
            let position = BlockPosition::new(
                chunk_base_x.checked_add(local_x)
                    .ok_or(ClientWorldError::CoordinateOverflow)?,
                section_base_y.checked_add(local_y)
                    .ok_or(ClientWorldError::CoordinateOverflow)?,
                chunk_base_z.checked_add(local_z)
                    .ok_or(ClientWorldError::CoordinateOverflow)?,
            );
            applied += usize::from(world.apply_block_update(position, state_id)?);
        }

        Ok(WorldUpdate::SectionBlocksChanged { records: records.len(), applied })
    }
}

fn field_str<'a>(value: &'a Value, field: &'static str) -> Result<&'a str, ClientWorldError> {
    value.get(field).and_then(Value::as_str)
        .ok_or(ClientWorldError::MissingField(field))
}

fn field_i32(value: &Value, field: &'static str) -> Result<i32, ClientWorldError> {
    value.get(field).and_then(Value::as_i64)
        .and_then(|number| i32::try_from(number).ok())
        .ok_or_else(|| ClientWorldError::InvalidField {
            field,
            value: value.get(field).map_or_else(|| "missing".into(), Value::to_string),
        })
}

fn nbt_i32(value: Option<&Value>) -> Option<i32> {
    let value = value?;
    if let Some(number) = value.as_i64() {
        return i32::try_from(number).ok();
    }
    let tagged = value.get("$mcai_nbt")?;
    let kind = tagged.get("type")?.as_str()?;
    if !matches!(kind, "byte" | "short" | "int" | "long") {
        return None;
    }
    let number = tagged.get("value")?.as_i64()?;
    i32::try_from(number).ok()
}

fn field_bytes(value: &Value, field: &'static str) -> Result<Vec<u8>, ClientWorldError> {
    let values = value.get(field).and_then(Value::as_array)
        .ok_or(ClientWorldError::MissingField(field))?;
    values.iter().map(|entry| {
        entry.as_u64().and_then(|number| u8::try_from(number).ok())
            .ok_or_else(|| ClientWorldError::InvalidField {
                field,
                value: entry.to_string(),
            })
    }).collect()
}

fn parse_position(value: &Value) -> Result<BlockPosition, ClientWorldError> {
    Ok(BlockPosition::new(
        field_i32(value, "x")?,
        field_i32(value, "y")?,
        field_i32(value, "z")?,
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{ClientWorld, WorldUpdate};
    use crate::{protocol::Writer, world::state::BlockPosition};

    fn nbt_int(value: i32) -> serde_json::Value {
        json!({ "$mcai_nbt": { "type": "int", "value": value } })
    }

    fn one_section_bytes() -> Vec<u8> {
        let mut writer = Writer::new();
        writer.i16(4096);
        writer.u8(0);
        writer.varint(5);
        writer.varint(0);
        writer.u8(0);
        writer.varint(2);
        writer.varint(0);
        writer.into_inner()
    }

    fn registry_packet() -> serde_json::Value {
        json!({
            "id": "minecraft:dimension_type",
            "entries": [
                {
                    "key": "minecraft:overworld",
                    "value": { "min_y": nbt_int(-64), "height": nbt_int(384) }
                },
                {
                    "key": "minecraft:test_dimension",
                    "value": { "min_y": nbt_int(0), "height": nbt_int(16) }
                }
            ]
        })
    }

    #[test]
    fn dimension_geometry_comes_from_registry_order() {
        let mut client = ClientWorld::new();
        assert!(client.apply_registry_packet(&registry_packet()).unwrap());
        assert_eq!(client.dimension_count(), 2);
        let update = client.apply_play_packet(
            "login",
            &json!({ "worldState": { "dimension": 1, "name": "minecraft:test_dimension" } }),
        ).unwrap();
        assert_eq!(update, WorldUpdate::DimensionChanged { dimension_id: 1 });
        let dimension = client.dimension().unwrap();
        assert_eq!(dimension.name, "minecraft:test_dimension");
        assert_eq!(dimension.min_y, 0);
        assert_eq!(dimension.height, 16);
        assert_eq!(client.world().unwrap().min_y, 0);
    }

    #[test]
    fn chunk_and_block_packet_updates_are_applied_and_unloaded() {
        let mut client = ClientWorld::new();
        client.apply_registry_packet(&registry_packet()).unwrap();
        client.apply_play_packet("login", &json!({
            "worldState": { "dimension": 1 }
        })).unwrap();

        let chunk_data: Vec<_> = one_section_bytes().into_iter()
            .map(serde_json::Value::from).collect();
        assert_eq!(client.apply_play_packet("map_chunk", &json!({
            "x": -1, "z": 2, "chunkData": chunk_data
        })).unwrap(), WorldUpdate::ChunkLoaded { x: -1, z: 2 });

        let position = BlockPosition::new(-15, 3, 34);
        assert_eq!(client.block_state(position).unwrap(), Some(5));

        assert_eq!(client.apply_play_packet("block_change", &json!({
            "location": { "x": -15, "y": 3, "z": 34 }, "type": 7
        })).unwrap(), WorldUpdate::BlockChanged { position, applied: true });
        assert_eq!(client.block_state(position).unwrap(), Some(7));

        let record = (9_u32 << 12) | (1 << 8) | (2 << 4) | 3;
        assert_eq!(client.apply_play_packet("multi_block_change", &json!({
            "chunkCoordinates": { "x": -1, "z": 2, "y": 0 },
            "records": [record]
        })).unwrap(), WorldUpdate::SectionBlocksChanged { records: 1, applied: 1 });
        assert_eq!(client.block_state(position).unwrap(), Some(9));

        assert_eq!(client.apply_play_packet("unload_chunk", &json!({
            "chunkX": -1, "chunkZ": 2
        })).unwrap(), WorldUpdate::ChunkUnloaded {
            x: -1, z: 2, existed: true
        });
        assert_eq!(client.block_state(position).unwrap(), None);
    }

    #[test]
    fn unrelated_packets_and_registries_are_ignored() {
        let mut client = ClientWorld::new();
        assert!(!client.apply_registry_packet(&json!({
            "id": "minecraft:block", "entries": []
        })).unwrap());
        assert_eq!(client.apply_play_packet("keep_alive", &json!({
            "keepAliveId": 1
        })).unwrap(), WorldUpdate::Ignored);
        assert!(client.world().is_none());
    }
}
