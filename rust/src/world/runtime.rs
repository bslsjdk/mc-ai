use serde_json::Value;
use thiserror::Error;

use super::{
    chunk::ChunkDecodeError,
    registry::{DimensionInfo, RegistryError, RegistryStore},
    shulker::{VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID, vanilla_block_id_from_state_id},
    state::{BlockEntitySnapshot, BlockPosition, WorldError, WorldState},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldUpdate {
    Ignored,
    DimensionChanged {
        dimension_id: i32,
    },
    ChunkLoaded {
        x: i32,
        z: i32,
    },
    ChunkUnloaded {
        x: i32,
        z: i32,
        existed: bool,
    },
    BlockChanged {
        position: BlockPosition,
        applied: bool,
    },
    BlockEntityChanged {
        position: BlockPosition,
        type_id: i32,
        has_nbt: bool,
        applied: bool,
    },
    BlockActionChanged {
        position: BlockPosition,
        event_type: u8,
        event_data: u8,
        applied: bool,
    },
    SectionBlocksChanged {
        records: usize,
        applied: usize,
    },
}

#[derive(Debug, Error)]
pub enum ClientWorldError {
    #[error("packet is missing required field {0}")]
    MissingField(&'static str),
    #[error("packet field {field} has invalid value {value}")]
    InvalidField { field: &'static str, value: String },
    #[error("arithmetic overflow while applying coordinates")]
    CoordinateOverflow,
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error(transparent)]
    World(#[from] WorldError),
    #[error(transparent)]
    Chunk(#[from] ChunkDecodeError),
}

#[derive(Debug, Default)]
pub struct ClientWorld {
    registries: RegistryStore,
    dimension: Option<DimensionInfo>,
    world: Option<WorldState>,
}

impl ClientWorld {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn apply_registry_packet(&mut self, data: &Value) -> Result<bool, ClientWorldError> {
        let is_dimension_registry =
            data.get("id").and_then(Value::as_str) == Some("minecraft:dimension_type");
        self.registries.apply_registry_data(data)?;

        if is_dimension_registry && let Some(active) = self.dimension.as_ref() {
            let refreshed = self.registries.dimension(active.registry_id)?;
            if refreshed != *active {
                self.world = Some(WorldState::new(refreshed.min_y, refreshed.height)?);
                self.dimension = Some(refreshed);
            }
        }
        Ok(is_dimension_registry)
    }

    pub fn apply_tags(&mut self, data: &Value) -> Result<(), ClientWorldError> {
        self.registries.apply_tags(data)?;
        Ok(())
    }

    pub fn apply_feature_flags(&mut self, data: &Value) -> Result<(), ClientWorldError> {
        self.registries.apply_feature_flags(data)?;
        Ok(())
    }

    pub fn apply_play_packet(
        &mut self,
        name: &str,
        data: &Value,
    ) -> Result<WorldUpdate, ClientWorldError> {
        match name {
            "login" | "respawn" => {
                let spawn = data
                    .get("worldState")
                    .ok_or(ClientWorldError::MissingField("worldState"))?;
                let dimension_id = field_i32(spawn, "dimension")?;
                let dimension = self.registries.dimension(dimension_id)?;
                self.world = Some(WorldState::new(dimension.min_y, dimension.height)?);
                self.dimension = Some(dimension);
                Ok(WorldUpdate::DimensionChanged { dimension_id })
            }
            "map_chunk" => {
                let x = field_i32(data, "x")?;
                let z = field_i32(data, "z")?;
                let bytes = field_bytes(data, "chunkData")?;
                let (min_y, max_y) = {
                    let world = self
                        .world
                        .as_ref()
                        .ok_or(ClientWorldError::MissingField("Join Game before map_chunk"))?;
                    (
                        world.min_y,
                        world
                            .min_y
                            .checked_add(world.height)
                            .ok_or(ClientWorldError::CoordinateOverflow)?,
                    )
                };
                let block_entities = parse_chunk_block_entities(data, x, z, min_y, max_y)?;
                let world = self
                    .world
                    .as_mut()
                    .ok_or(ClientWorldError::MissingField("Join Game before map_chunk"))?;
                world.decode_and_insert_chunk(x, z, &bytes)?;
                world.replace_chunk_block_entities(x, z, block_entities);
                Ok(WorldUpdate::ChunkLoaded { x, z })
            }
            "tile_entity_data" => {
                let position = parse_position(
                    data.get("location")
                        .ok_or(ClientWorldError::MissingField("location"))?,
                )?;
                let type_id = field_i32(data, "action")?;
                let nbt_data = data
                    .get("nbtData")
                    .filter(|value| !value.is_null())
                    .cloned();
                let has_nbt = nbt_data.is_some();
                let world = self.world.as_mut().ok_or(ClientWorldError::MissingField(
                    "Join Game before tile_entity_data",
                ))?;
                let applied =
                    world.set_block_entity(position, BlockEntitySnapshot { type_id, nbt_data });
                Ok(WorldUpdate::BlockEntityChanged {
                    position,
                    type_id,
                    has_nbt,
                    applied,
                })
            }
            "block_action" => {
                let position = parse_position(
                    data.get("location")
                        .ok_or(ClientWorldError::MissingField("location"))?,
                )?;
                let block_id = field_i32(data, "blockId")?;
                // Pinned 1.21.1 minecraft-data block IDs for all 17 Shulker variants.
                if !(613..=629).contains(&block_id) {
                    return Ok(WorldUpdate::Ignored);
                }
                let event_type = field_u8(data, "byte1")?;
                let event_data = field_u8(data, "byte2")?;
                let world = self.world.as_mut().ok_or(ClientWorldError::MissingField(
                    "Join Game before block_action",
                ))?;
                let state_block_id = world
                    .block_state(position)?
                    .and_then(vanilla_block_id_from_state_id);
                // Vanilla creates BlockEntityProvider instances locally from the
                // block state. An empty Shulker placed in an already-loaded chunk
                // does not send tile_entity_data (its default toUpdatePacket is null).
                // Therefore no snapshot is valid implicit local-BE context; an explicit
                // snapshot, when present, must have the built-in Shulker type.
                let has_valid_shulker_block_entity =
                    world.block_entity(position).is_none_or(|entity| {
                        entity.type_id == VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID
                    });
                let applied = state_block_id == Some(block_id)
                    && has_valid_shulker_block_entity
                    && world.apply_shulker_block_action(position, event_type, event_data);
                Ok(WorldUpdate::BlockActionChanged {
                    position,
                    event_type,
                    event_data,
                    applied,
                })
            }
            "unload_chunk" => {
                let x = field_i32(data, "chunkX")?;
                let z = field_i32(data, "chunkZ")?;
                let world = self.world.as_mut().ok_or(ClientWorldError::MissingField(
                    "Join Game before unload_chunk",
                ))?;
                let existed = world.unload_chunk(x, z);
                Ok(WorldUpdate::ChunkUnloaded { x, z, existed })
            }
            "block_change" => {
                let position = parse_position(
                    data.get("location")
                        .ok_or(ClientWorldError::MissingField("location"))?,
                )?;
                let state_id = field_i32(data, "type")?;
                let world = self.world.as_mut().ok_or(ClientWorldError::MissingField(
                    "Join Game before block_change",
                ))?;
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

    pub fn registries(&self) -> &RegistryStore {
        &self.registries
    }

    pub fn world(&self) -> Option<&WorldState> {
        self.world.as_ref()
    }

    pub fn world_mut(&mut self) -> Option<&mut WorldState> {
        self.world.as_mut()
    }

    pub fn dimension_count(&self) -> usize {
        self.registries
            .registry("minecraft:dimension_type")
            .map_or(0, |registry| registry.len())
    }

    pub fn block_state(&self, position: BlockPosition) -> Result<Option<i32>, ClientWorldError> {
        match self.world.as_ref() {
            Some(world) => Ok(world.block_state(position)?),
            None => Ok(None),
        }
    }

    pub fn block_entity(&self, position: BlockPosition) -> Option<&BlockEntitySnapshot> {
        self.world.as_ref()?.block_entity(position)
    }

    /// Current Vanilla outline animation progress for a Shulker block state.
    ///
    /// Vanilla creates its BlockEntityProvider locally when the block state is
    /// applied, so an absent network snapshot means a known, newly-closed Shulker.
    /// An explicit snapshot with a different type is inconsistent and returns None.
    pub fn shulker_outline_progress(&self, position: BlockPosition) -> Option<f32> {
        let world = self.world.as_ref()?;
        let state_id = world.block_state(position).ok().flatten()?;
        vanilla_block_id_from_state_id(state_id)?;
        if world
            .block_entity(position)
            .is_some_and(|entity| entity.type_id != VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID)
        {
            return None;
        }
        Some(
            world
                .shulker_animation(position)
                .map_or(0.0, |animation| animation.current_progress()),
        )
    }

    /// Advance synchronized client-side block-entity animation state by one game tick.
    pub fn tick_block_entities(&mut self) {
        if let Some(world) = self.world.as_mut() {
            world.tick_shulker_animations();
        }
    }

    fn apply_section_block_updates(
        &mut self,
        data: &Value,
    ) -> Result<WorldUpdate, ClientWorldError> {
        let coordinates = data
            .get("chunkCoordinates")
            .ok_or(ClientWorldError::MissingField("chunkCoordinates"))?;
        let chunk_x = field_i32(coordinates, "x")?;
        let chunk_z = field_i32(coordinates, "z")?;
        let section_y = field_i32(coordinates, "y")?;
        let records = data
            .get("records")
            .and_then(Value::as_array)
            .ok_or(ClientWorldError::MissingField("records"))?;
        let world = self.world.as_mut().ok_or(ClientWorldError::MissingField(
            "Join Game before multi_block_change",
        ))?;

        let chunk_base_x = chunk_x
            .checked_mul(16)
            .ok_or(ClientWorldError::CoordinateOverflow)?;
        let chunk_base_z = chunk_z
            .checked_mul(16)
            .ok_or(ClientWorldError::CoordinateOverflow)?;
        let section_base_y = section_y
            .checked_mul(16)
            .ok_or(ClientWorldError::CoordinateOverflow)?;

        let mut applied = 0;
        for record in records {
            let raw = record
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| ClientWorldError::InvalidField {
                    field: "records",
                    value: record.to_string(),
                })?;
            let state_id =
                i32::try_from(raw >> 12).map_err(|_| ClientWorldError::InvalidField {
                    field: "record state ID",
                    value: (raw >> 12).to_string(),
                })?;
            let local = raw & 0x0fff;
            let local_x = ((local >> 8) & 0x0f) as i32;
            let local_z = ((local >> 4) & 0x0f) as i32;
            let local_y = (local & 0x0f) as i32;
            let position = BlockPosition::new(
                chunk_base_x
                    .checked_add(local_x)
                    .ok_or(ClientWorldError::CoordinateOverflow)?,
                section_base_y
                    .checked_add(local_y)
                    .ok_or(ClientWorldError::CoordinateOverflow)?,
                chunk_base_z
                    .checked_add(local_z)
                    .ok_or(ClientWorldError::CoordinateOverflow)?,
            );
            applied += usize::from(world.apply_block_update(position, state_id)?);
        }

        Ok(WorldUpdate::SectionBlocksChanged {
            records: records.len(),
            applied,
        })
    }
}

fn parse_chunk_block_entities(
    packet: &Value,
    chunk_x: i32,
    chunk_z: i32,
    min_y: i32,
    max_y: i32,
) -> Result<Vec<(BlockPosition, BlockEntitySnapshot)>, ClientWorldError> {
    let Some(entries) = packet.get("blockEntities") else {
        return Ok(Vec::new());
    };
    let entries = entries
        .as_array()
        .ok_or_else(|| ClientWorldError::InvalidField {
            field: "blockEntities",
            value: entries.to_string(),
        })?;
    let base_x = chunk_x
        .checked_mul(16)
        .ok_or(ClientWorldError::CoordinateOverflow)?;
    let base_z = chunk_z
        .checked_mul(16)
        .ok_or(ClientWorldError::CoordinateOverflow)?;
    let mut parsed = Vec::with_capacity(entries.len());

    for entry in entries {
        let local_x = field_i32(entry, "x")?;
        let y = field_i32(entry, "y")?;
        let local_z = field_i32(entry, "z")?;
        if !(0..16).contains(&local_x) || !(0..16).contains(&local_z) {
            return Err(ClientWorldError::InvalidField {
                field: "block entity local coordinates",
                value: format!("x={local_x}, z={local_z}"),
            });
        }
        if !(min_y..max_y).contains(&y) {
            return Err(ClientWorldError::InvalidField {
                field: "block entity y coordinate",
                value: y.to_string(),
            });
        }
        let position = BlockPosition::new(
            base_x
                .checked_add(local_x)
                .ok_or(ClientWorldError::CoordinateOverflow)?,
            y,
            base_z
                .checked_add(local_z)
                .ok_or(ClientWorldError::CoordinateOverflow)?,
        );
        let type_id = field_i32(entry, "type")?;
        let nbt_data = entry
            .get("nbtData")
            .filter(|value| !value.is_null())
            .cloned();
        parsed.push((position, BlockEntitySnapshot { type_id, nbt_data }));
    }

    Ok(parsed)
}

fn field_i32(value: &Value, field: &'static str) -> Result<i32, ClientWorldError> {
    value
        .get(field)
        .and_then(Value::as_i64)
        .and_then(|number| i32::try_from(number).ok())
        .ok_or_else(|| ClientWorldError::InvalidField {
            field,
            value: value
                .get(field)
                .map_or_else(|| "missing".into(), Value::to_string),
        })
}

fn field_u8(value: &Value, field: &'static str) -> Result<u8, ClientWorldError> {
    value
        .get(field)
        .and_then(Value::as_u64)
        .and_then(|number| u8::try_from(number).ok())
        .ok_or_else(|| ClientWorldError::InvalidField {
            field,
            value: value
                .get(field)
                .map_or_else(|| "missing".into(), Value::to_string),
        })
}

fn field_bytes(value: &Value, field: &'static str) -> Result<Vec<u8>, ClientWorldError> {
    let values = value
        .get(field)
        .and_then(Value::as_array)
        .ok_or(ClientWorldError::MissingField(field))?;
    values
        .iter()
        .map(|entry| {
            entry
                .as_u64()
                .and_then(|number| u8::try_from(number).ok())
                .ok_or_else(|| ClientWorldError::InvalidField {
                    field,
                    value: entry.to_string(),
                })
        })
        .collect()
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

    fn registry_packet() -> serde_json::Value {
        json!({
            "id": "minecraft:dimension_type",
            "entries": [
                {
                    "key": "minecraft:overworld",
                    "value": {
                        "min_y": nbt_int(-64),
                        "height": nbt_int(384),
                        "logical_height": nbt_int(384)
                    }
                },
                {
                    "key": "minecraft:test_dimension",
                    "value": {
                        "min_y": nbt_int(0),
                        "height": nbt_int(16),
                        "logical_height": nbt_int(16)
                    }
                }
            ]
        })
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

    #[test]
    fn dimension_geometry_is_resolved_from_the_shared_registry_store() {
        let mut client = ClientWorld::new();
        assert!(client.apply_registry_packet(&registry_packet()).unwrap());
        assert_eq!(client.dimension_count(), 2);
        let update = client
            .apply_play_packet("login", &json!({ "worldState": { "dimension": 1 } }))
            .unwrap();
        assert_eq!(update, WorldUpdate::DimensionChanged { dimension_id: 1 });
        let dimension = client.dimension().unwrap();
        assert_eq!(dimension.key, "minecraft:test_dimension");
        assert_eq!(dimension.min_y, 0);
        assert_eq!(dimension.height, 16);
        assert_eq!(client.world().unwrap().min_y, 0);
    }

    #[test]
    fn chunk_and_block_packet_updates_are_applied_and_unloaded() {
        let mut client = ClientWorld::new();
        client.apply_registry_packet(&registry_packet()).unwrap();
        client
            .apply_play_packet(
                "login",
                &json!({
                    "worldState": { "dimension": 1 }
                }),
            )
            .unwrap();

        let chunk_data: Vec<_> = one_section_bytes()
            .into_iter()
            .map(serde_json::Value::from)
            .collect();
        assert_eq!(
            client
                .apply_play_packet(
                    "map_chunk",
                    &json!({
                        "x": -1, "z": 2, "chunkData": chunk_data
                    }),
                )
                .unwrap(),
            WorldUpdate::ChunkLoaded { x: -1, z: 2 }
        );

        let position = BlockPosition::new(-15, 3, 34);
        assert_eq!(client.block_state(position).unwrap(), Some(5));

        assert_eq!(
            client
                .apply_play_packet(
                    "block_change",
                    &json!({
                        "location": { "x": -15, "y": 3, "z": 34 }, "type": 7
                    })
                )
                .unwrap(),
            WorldUpdate::BlockChanged {
                position,
                applied: true
            }
        );
        assert_eq!(client.block_state(position).unwrap(), Some(7));

        let record = (9_u32 << 12) | (1 << 8) | (2 << 4) | 3;
        assert_eq!(
            client
                .apply_play_packet(
                    "multi_block_change",
                    &json!({
                        "chunkCoordinates": { "x": -1, "z": 2, "y": 0 },
                        "records": [record]
                    }),
                )
                .unwrap(),
            WorldUpdate::SectionBlocksChanged {
                records: 1,
                applied: 1
            }
        );
        assert_eq!(client.block_state(position).unwrap(), Some(9));

        assert_eq!(
            client
                .apply_play_packet(
                    "unload_chunk",
                    &json!({
                        "chunkX": -1, "chunkZ": 2
                    })
                )
                .unwrap(),
            WorldUpdate::ChunkUnloaded {
                x: -1,
                z: 2,
                existed: true
            }
        );
        assert_eq!(client.block_state(position).unwrap(), None);
    }

    #[test]
    fn chunk_and_tile_entity_packets_keep_authoritative_block_entity_snapshots() {
        let mut client = ClientWorld::new();
        client.apply_registry_packet(&registry_packet()).unwrap();
        client
            .apply_play_packet("login", &json!({ "worldState": { "dimension": 1 } }))
            .unwrap();

        let chunk_data: Vec<_> = one_section_bytes()
            .into_iter()
            .map(serde_json::Value::from)
            .collect();
        let position = BlockPosition::new(-15, 3, 34);
        assert_eq!(
            client
                .apply_play_packet(
                    "map_chunk",
                    &json!({
                        "x": -1,
                        "z": 2,
                        "chunkData": chunk_data,
                        "blockEntities": [{
                            "x": 1,
                            "y": 3,
                            "z": 2,
                            "type": 7,
                            "nbtData": { "id": "minecraft:chest", "CustomName": "test" }
                        }]
                    }),
                )
                .unwrap(),
            WorldUpdate::ChunkLoaded { x: -1, z: 2 }
        );
        let snapshot = client.block_entity(position).unwrap();
        assert_eq!(snapshot.type_id, 7);
        assert_eq!(snapshot.nbt_data.as_ref().unwrap()["id"], "minecraft:chest");

        assert_eq!(
            client
                .apply_play_packet(
                    "tile_entity_data",
                    &json!({
                        "location": { "x": -15, "y": 3, "z": 34 },
                        "action": 9,
                        "nbtData": { "id": "minecraft:barrel", "CustomName": "updated" }
                    }),
                )
                .unwrap(),
            WorldUpdate::BlockEntityChanged {
                position,
                type_id: 9,
                has_nbt: true,
                applied: true
            }
        );
        let snapshot = client.block_entity(position).unwrap();
        assert_eq!(snapshot.type_id, 9);
        assert_eq!(
            snapshot.nbt_data.as_ref().unwrap()["id"],
            "minecraft:barrel"
        );

        let replacement_chunk_data: Vec<_> = one_section_bytes()
            .into_iter()
            .map(serde_json::Value::from)
            .collect();
        client
            .apply_play_packet(
                "map_chunk",
                &json!({
                    "x": -1,
                    "z": 2,
                    "chunkData": replacement_chunk_data,
                    "blockEntities": []
                }),
            )
            .unwrap();
        assert!(client.block_entity(position).is_none());

        client
            .apply_play_packet(
                "map_chunk",
                &json!({
                    "x": -1,
                    "z": 2,
                    "chunkData": one_section_bytes()
                        .into_iter()
                        .map(serde_json::Value::from)
                        .collect::<Vec<_>>(),
                    "blockEntities": [{
                        "x": 1,
                        "y": 3,
                        "z": 2,
                        "type": 9,
                        "nbtData": null
                    }]
                }),
            )
            .unwrap();
        assert_eq!(client.block_entity(position).unwrap().type_id, 9);
        assert!(client.block_entity(position).unwrap().nbt_data.is_none());

        client
            .apply_play_packet("unload_chunk", &json!({ "chunkX": -1, "chunkZ": 2 }))
            .unwrap();
        assert!(client.block_entity(position).is_none());
    }

    #[test]
    fn tile_entity_update_for_unloaded_chunk_is_ignored_without_orphan_snapshot() {
        let mut client = ClientWorld::new();
        client.apply_registry_packet(&registry_packet()).unwrap();
        client
            .apply_play_packet("login", &json!({ "worldState": { "dimension": 1 } }))
            .unwrap();

        let position = BlockPosition::new(-1, 0, 17);
        assert_eq!(
            client
                .apply_play_packet(
                    "tile_entity_data",
                    &json!({
                        "location": { "x": -1, "y": 0, "z": 17 },
                        "action": 9,
                        "nbtData": { "id": "minecraft:barrel" }
                    }),
                )
                .unwrap(),
            WorldUpdate::BlockEntityChanged {
                position,
                type_id: 9,
                has_nbt: true,
                applied: false
            }
        );
        assert!(client.block_entity(position).is_none());

        let chunk_data: Vec<_> = one_section_bytes()
            .into_iter()
            .map(serde_json::Value::from)
            .collect();
        client
            .apply_play_packet(
                "map_chunk",
                &json!({
                    "x": 0,
                    "z": 0,
                    "chunkData": chunk_data,
                    "blockEntities": []
                }),
            )
            .unwrap();
        let outside_dimension = BlockPosition::new(0, 16, 0);
        assert_eq!(
            client
                .apply_play_packet(
                    "tile_entity_data",
                    &json!({
                        "location": { "x": 0, "y": 16, "z": 0 },
                        "action": 9,
                        "nbtData": { "id": "minecraft:barrel" }
                    }),
                )
                .unwrap(),
            WorldUpdate::BlockEntityChanged {
                position: outside_dimension,
                type_id: 9,
                has_nbt: true,
                applied: false
            }
        );
        assert!(client.block_entity(outside_dimension).is_none());
    }

    #[test]
    fn malformed_chunk_block_entity_coordinates_do_not_partially_load_chunk() {
        let mut client = ClientWorld::new();
        client.apply_registry_packet(&registry_packet()).unwrap();
        client
            .apply_play_packet("login", &json!({ "worldState": { "dimension": 1 } }))
            .unwrap();

        let result = client.apply_play_packet(
            "map_chunk",
            &json!({
                "x": 0,
                "z": 0,
                "chunkData": one_section_bytes()
                    .into_iter()
                    .map(serde_json::Value::from)
                    .collect::<Vec<_>>(),
                "blockEntities": [{
                    "x": 16,
                    "y": 0,
                    "z": 0,
                    "type": 1,
                    "nbtData": null
                }]
            }),
        );
        assert!(matches!(
            result,
            Err(super::ClientWorldError::InvalidField {
                field: "block entity local coordinates",
                ..
            })
        ));
        assert!(client.world().unwrap().chunk(0, 0).is_none());
        assert_eq!(client.world().unwrap().block_entity_count(), 0);

        let out_of_range_y = client.apply_play_packet(
            "map_chunk",
            &json!({
                "x": 0,
                "z": 0,
                "chunkData": one_section_bytes()
                    .into_iter()
                    .map(serde_json::Value::from)
                    .collect::<Vec<_>>(),
                "blockEntities": [{
                    "x": 0,
                    "y": 16,
                    "z": 0,
                    "type": 1,
                    "nbtData": null
                }]
            }),
        );
        assert!(matches!(
            out_of_range_y,
            Err(super::ClientWorldError::InvalidField {
                field: "block entity y coordinate",
                ..
            })
        ));
        assert!(client.world().unwrap().chunk(0, 0).is_none());
    }

    #[test]
    fn unrelated_packets_and_registries_are_ignored() {
        let mut client = ClientWorld::new();
        assert!(
            !client
                .apply_registry_packet(&json!({
                    "id": "minecraft:block", "entries": []
                }))
                .unwrap()
        );
        assert_eq!(
            client
                .apply_play_packet(
                    "keep_alive",
                    &json!({
                        "keepAliveId": 1
                    })
                )
                .unwrap(),
            WorldUpdate::Ignored
        );
        assert!(client.world().is_none());
    }
}

#[cfg(test)]
mod shulker_block_action_tests {
    use serde_json::json;

    use super::{ClientWorld, WorldUpdate};
    use crate::protocol::Writer;
    use crate::world::shulker::{
        ShulkerAnimationStage, VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID,
    };
    use crate::world::state::BlockPosition;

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

    fn loaded_world() -> ClientWorld {
        let mut client = ClientWorld::new();
        client
            .apply_registry_packet(&json!({
                "id": "minecraft:dimension_type",
                "entries": [{
                    "key": "minecraft:overworld",
                    "value": {
                        "min_y": nbt_int(-64),
                        "height": nbt_int(16),
                        "logical_height": nbt_int(16)
                    }
                }]
            }))
            .unwrap();
        client
            .apply_play_packet("login", &json!({ "worldState": { "dimension": 0 } }))
            .unwrap();
        let chunk_data: Vec<_> = one_section_bytes()
            .into_iter()
            .map(serde_json::Value::from)
            .collect();
        client
            .apply_play_packet(
                "map_chunk",
                &json!({ "x": 0, "z": 0, "chunkData": chunk_data }),
            )
            .unwrap();
        client
    }

    fn place_shulker(
        client: &mut ClientWorld,
        position: BlockPosition,
        state_id: i32,
        be_type: i32,
    ) {
        client
            .apply_play_packet(
                "block_change",
                &json!({
                    "location": { "x": position.x, "y": position.y, "z": position.z },
                    "type": state_id
                }),
            )
            .unwrap();
        client
            .apply_play_packet(
                "tile_entity_data",
                &json!({
                    "location": { "x": position.x, "y": position.y, "z": position.z },
                    "action": be_type,
                    "nbtData": null
                }),
            )
            .unwrap();
    }

    fn block_action(
        client: &mut ClientWorld,
        position: BlockPosition,
        block_id: i32,
        event_type: u8,
        event_data: u8,
    ) -> WorldUpdate {
        client
            .apply_play_packet(
                "block_action",
                &json!({
                    "location": { "x": position.x, "y": position.y, "z": position.z },
                    "byte1": event_type,
                    "byte2": event_data,
                    "blockId": block_id
                }),
            )
            .unwrap()
    }

    #[test]
    fn shulker_block_action_updates_animation_and_ticks_independently() {
        let mut client = loaded_world();
        let position = BlockPosition::new(0, -64, 0);
        place_shulker(
            &mut client,
            position,
            12562,
            VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID,
        );

        assert_eq!(
            block_action(&mut client, position, 613, 1, 1),
            WorldUpdate::BlockActionChanged {
                position,
                event_type: 1,
                event_data: 1,
                applied: true
            }
        );

        for _ in 0..10 {
            client.tick_block_entities();
        }
        let animation = client.world().unwrap().shulker_animation(position).unwrap();
        assert_eq!(animation.stage(), ShulkerAnimationStage::Opened);
        assert!((animation.current_progress() - 1.0).abs() <= 1.0e-6);
        assert_eq!(client.shulker_outline_progress(position), Some(1.0));
    }

    #[test]
    fn block_action_requires_matching_state_block_id_and_shulker_block_entity() {
        let mut client = loaded_world();
        let position = BlockPosition::new(0, -64, 0);
        client
            .apply_play_packet(
                "block_change",
                &json!({
                    "location": { "x": 0, "y": -64, "z": 0 },
                    "type": 12562
                }),
            )
            .unwrap();

        assert_eq!(
            block_action(&mut client, position, 612, 1, 1),
            WorldUpdate::Ignored
        );
        // The Shulker block state creates its built-in block entity locally;
        // a separate tile_entity_data packet is not required for an empty box.
        assert_eq!(
            block_action(&mut client, position, 613, 1, 1),
            WorldUpdate::BlockActionChanged {
                position,
                event_type: 1,
                event_data: 1,
                applied: true
            }
        );
        assert!(
            client
                .world()
                .unwrap()
                .shulker_animation(position)
                .is_some()
        );

        // An explicit chest snapshot at a Shulker state is inconsistent and
        // invalidates the animation identity.

        client
            .apply_play_packet(
                "tile_entity_data",
                &json!({
                    "location": { "x": 0, "y": -64, "z": 0 },
                    "action": 1,
                    "nbtData": null
                }),
            )
            .unwrap();
        assert_eq!(
            block_action(&mut client, position, 613, 1, 1),
            WorldUpdate::BlockActionChanged {
                position,
                event_type: 1,
                event_data: 1,
                applied: false
            }
        );
        assert!(
            client
                .world()
                .unwrap()
                .shulker_animation(position)
                .is_none()
        );
        assert_eq!(client.shulker_outline_progress(position), None);
    }

    #[test]
    fn a_new_shulker_block_state_has_a_local_closed_outline_without_network_snapshot() {
        let mut client = loaded_world();
        let position = BlockPosition::new(0, -64, 0);
        client
            .apply_play_packet(
                "block_change",
                &json!({
                    "location": { "x": 0, "y": -64, "z": 0 },
                    "type": 12562
                }),
            )
            .unwrap();
        assert!(client.block_entity(position).is_none());
        assert_eq!(client.shulker_outline_progress(position), Some(0.0));
    }

    #[test]
    fn facing_and_color_changes_preserve_shared_shulker_block_entity_identity() {
        let mut client = loaded_world();
        let position = BlockPosition::new(0, -64, 0);
        place_shulker(
            &mut client,
            position,
            12_562,
            VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID,
        );
        block_action(&mut client, position, 613, 1, 1);
        for _ in 0..4 {
            client.tick_block_entities();
        }
        assert!(
            client
                .world()
                .unwrap()
                .shulker_animation(position)
                .is_some()
        );
        assert_eq!(client.block_entity(position).unwrap().type_id, 23);
        assert!((client.shulker_outline_progress(position).unwrap() - 0.4).abs() < 1.0e-6);

        // Facing is a property of the same concrete block, so Vanilla retains
        // the existing block entity and its in-flight animation.
        client
            .apply_play_packet(
                "block_change",
                &json!({
                    "location": { "x": 0, "y": -64, "z": 0 },
                    "type": 12_563
                }),
            )
            .unwrap();
        assert!(
            client
                .world()
                .unwrap()
                .shulker_animation(position)
                .is_some()
        );
        assert_eq!(client.block_entity(position).unwrap().type_id, 23);
        assert!((client.shulker_outline_progress(position).unwrap() - 0.4).abs() < 1.0e-6);

        // The next six-state group is a different Block instance/color.
        // Although it shares BlockEntityType.SHULKER_BOX, Vanilla removes the
        // previous BE because oldState.isOf(newState.getBlock()) is false,
        // then constructs a new closed BE for the new color variant.
        client
            .apply_play_packet(
                "block_change",
                &json!({
                    "location": { "x": 0, "y": -64, "z": 0 },
                    "type": 12_568
                }),
            )
            .unwrap();
        assert!(
            client
                .world()
                .unwrap()
                .shulker_animation(position)
                .is_none()
        );
        assert!(client.block_entity(position).is_none());
        assert_eq!(client.shulker_outline_progress(position), Some(0.0));
    }

    #[test]
    fn block_replacement_clears_shulker_animation_state() {
        let mut client = loaded_world();
        let position = BlockPosition::new(0, -64, 0);
        place_shulker(
            &mut client,
            position,
            12562,
            VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID,
        );
        block_action(&mut client, position, 613, 1, 1);
        assert!(
            client
                .world()
                .unwrap()
                .shulker_animation(position)
                .is_some()
        );

        client
            .apply_play_packet(
                "block_change",
                &json!({ "location": { "x": 0, "y": -64, "z": 0 }, "type": 5 }),
            )
            .unwrap();
        assert!(
            client
                .world()
                .unwrap()
                .shulker_animation(position)
                .is_none()
        );
        assert_eq!(client.shulker_outline_progress(position), None);

        // Replacing the block with a Shulker again must not resurrect its old
        // network snapshot. Vanilla nevertheless creates a new closed local BE
        // from the block state, so the outline is known at zero extension.
        client
            .apply_play_packet(
                "block_change",
                &json!({ "location": { "x": 0, "y": -64, "z": 0 }, "type": 12562 }),
            )
            .unwrap();
        assert!(client.block_entity(position).is_none());
        assert_eq!(client.shulker_outline_progress(position), Some(0.0));

        client
            .apply_play_packet(
                "tile_entity_data",
                &json!({
                    "location": { "x": 0, "y": -64, "z": 0 },
                    "action": VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID,
                    "nbtData": null
                }),
            )
            .unwrap();
        assert_eq!(client.shulker_outline_progress(position), Some(0.0));
    }
}
