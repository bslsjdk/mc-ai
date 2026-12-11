//! Loaded chunk columns and authoritative world block state.

use std::collections::HashMap;

use serde_json::Value;
use thiserror::Error;

use crate::protocol::Reader;

use super::{
    chunk::{ChunkDecodeError, ChunkSection, decode_sections},
    shulker::{ShulkerAnimation, vanilla_block_id_from_state_id},
};

/// Absolute block coordinates in the current dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockPosition {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPosition {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// Decode Minecraft's packed BlockPos long (26 X, 26 Z, 12 Y bits).
    pub const fn from_packed(value: i64) -> Self {
        let x = (value >> 38) as i32;
        let y = (value << 52 >> 52) as i32;
        let z = (value << 26 >> 38) as i32;
        Self { x, y, z }
    }

    pub const fn chunk_x(self) -> i32 {
        self.x.div_euclid(16)
    }

    pub const fn chunk_z(self) -> i32 {
        self.z.div_euclid(16)
    }

    pub const fn local_x(self) -> usize {
        self.x.rem_euclid(16) as usize
    }

    pub const fn local_z(self) -> usize {
        self.z.rem_euclid(16) as usize
    }
}

/// A server-synchronized block-entity snapshot attached to one loaded block.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockEntitySnapshot {
    /// Raw Vanilla 1.21.1 block-entity type registry ID from the packet.
    pub type_id: i32,
    /// Decoded anonymous NBT payload. Some packet updates carry no payload.
    pub nbt_data: Option<Value>,
}

/// A loaded 16x16 chunk column with sparse server updates over the palette base.
#[derive(Debug, Clone)]
pub struct ChunkColumn {
    pub x: i32,
    pub z: i32,
    pub sections: Vec<ChunkSection>,
    /// Key is (section index, vanilla linear block index).
    block_patches: HashMap<(usize, usize), i32>,
}

impl ChunkColumn {
    pub fn decode(
        x: i32,
        z: i32,
        section_bytes: &[u8],
        section_count: usize,
    ) -> Result<Self, WorldError> {
        let mut reader = Reader::new(section_bytes);
        let sections = decode_sections(&mut reader, section_count)?;
        if !reader.is_empty() {
            return Err(WorldError::TrailingSectionBytes(reader.remaining()));
        }
        Ok(Self {
            x,
            z,
            sections,
            block_patches: HashMap::new(),
        })
    }

    pub fn block_state(
        &self,
        position: BlockPosition,
        min_y: i32,
    ) -> Result<Option<i32>, ChunkDecodeError> {
        if position.chunk_x() != self.x || position.chunk_z() != self.z {
            return Ok(None);
        }
        let relative_y = position.y - min_y;
        if relative_y < 0 {
            return Ok(None);
        }
        let section_index = (relative_y / 16) as usize;
        let Some(section) = self.sections.get(section_index) else {
            return Ok(None);
        };
        let local_y = (relative_y % 16) as usize;
        let index = (local_y << 8) | (position.local_z() << 4) | position.local_x();
        if let Some(value) = self.block_patches.get(&(section_index, index)) {
            return Ok(Some(*value));
        }
        Ok(Some(section.block_states.get_index(index)?))
    }

    /// Apply an authoritative block update without rebuilding the packed palette.
    pub fn set_block_state(
        &mut self,
        position: BlockPosition,
        min_y: i32,
        state_id: i32,
    ) -> Result<bool, ChunkDecodeError> {
        if position.chunk_x() != self.x || position.chunk_z() != self.z {
            return Ok(false);
        }
        let relative_y = position.y - min_y;
        if relative_y < 0 {
            return Ok(false);
        }
        let section_index = (relative_y / 16) as usize;
        let Some(section) = self.sections.get(section_index) else {
            return Ok(false);
        };
        let local_y = (relative_y % 16) as usize;
        let index = (local_y << 8) | (position.local_z() << 4) | position.local_x();
        let base_state = section.block_states.get_index(index)?;
        if base_state == state_id {
            self.block_patches.remove(&(section_index, index));
        } else {
            self.block_patches.insert((section_index, index), state_id);
        }
        Ok(true)
    }

    pub fn patched_block_count(&self) -> usize {
        self.block_patches.len()
    }
}

/// World-level invalid data/configuration errors.
#[derive(Debug, Error)]
pub enum WorldError {
    #[error(transparent)]
    Chunk(#[from] ChunkDecodeError),
    #[error("chunk section payload has {0} trailing bytes")]
    TrailingSectionBytes(usize),
    #[error("invalid dimension height {height} or minimum Y {min_y}")]
    InvalidDimension { min_y: i32, height: i32 },
}

/// Loaded world model. The registry maps raw block IDs to semantic names outside
/// this layer; the world stores compact raw IDs to keep packet ingestion cheap.
#[derive(Debug, Clone)]
pub struct WorldState {
    pub min_y: i32,
    pub height: i32,
    chunks: HashMap<(i32, i32), ChunkColumn>,
    block_entities: HashMap<BlockPosition, BlockEntitySnapshot>,
    shulker_animations: HashMap<BlockPosition, ShulkerAnimation>,
}

impl WorldState {
    pub fn new(min_y: i32, height: i32) -> Result<Self, WorldError> {
        if height <= 0 || height % 16 != 0 || min_y.rem_euclid(16) != 0 {
            return Err(WorldError::InvalidDimension { min_y, height });
        }
        Ok(Self {
            min_y,
            height,
            chunks: HashMap::new(),
            block_entities: HashMap::new(),
            shulker_animations: HashMap::new(),
        })
    }

    pub fn insert_chunk(&mut self, chunk: ChunkColumn) -> Option<ChunkColumn> {
        let (x, z) = (chunk.x, chunk.z);
        self.block_entities
            .retain(|position, _| position.chunk_x() != x || position.chunk_z() != z);
        self.shulker_animations
            .retain(|position, _| position.chunk_x() != x || position.chunk_z() != z);
        self.chunks.insert((x, z), chunk)
    }

    pub fn decode_and_insert_chunk(
        &mut self,
        x: i32,
        z: i32,
        section_bytes: &[u8],
    ) -> Result<(), WorldError> {
        let section_count = (self.height / 16) as usize;
        let chunk = ChunkColumn::decode(x, z, section_bytes, section_count)?;
        self.insert_chunk(chunk);
        Ok(())
    }

    pub fn unload_chunk(&mut self, x: i32, z: i32) -> bool {
        let existed = self.chunks.remove(&(x, z)).is_some();
        self.block_entities
            .retain(|position, _| position.chunk_x() != x || position.chunk_z() != z);
        self.shulker_animations
            .retain(|position, _| position.chunk_x() != x || position.chunk_z() != z);
        existed
    }

    /// Replace all block-entity snapshots belonging to a newly received chunk.
    pub fn replace_chunk_block_entities(
        &mut self,
        chunk_x: i32,
        chunk_z: i32,
        entries: impl IntoIterator<Item = (BlockPosition, BlockEntitySnapshot)>,
    ) {
        self.block_entities
            .retain(|position, _| position.chunk_x() != chunk_x || position.chunk_z() != chunk_z);
        self.shulker_animations
            .retain(|position, _| position.chunk_x() != chunk_x || position.chunk_z() != chunk_z);
        self.block_entities.extend(entries);
    }

    /// Apply one authoritative tile-entity-data packet.
    pub fn set_block_entity(
        &mut self,
        position: BlockPosition,
        snapshot: BlockEntitySnapshot,
    ) -> bool {
        let Some(max_y) = self.min_y.checked_add(self.height) else {
            return false;
        };
        if position.y < self.min_y
            || position.y >= max_y
            || !self
                .chunks
                .contains_key(&(position.chunk_x(), position.chunk_z()))
        {
            return false;
        }
        if snapshot.type_id != crate::world::shulker::VANILLA_1_21_1_SHULKER_BLOCK_ENTITY_TYPE_ID
            && self
                .block_state(position)
                .ok()
                .flatten()
                .is_some_and(is_shulker_block_state)
        {
            // An explicit non-Shulker BE snapshot cannot retain a Shulker's
            // previous animation identity at this position.
            self.shulker_animations.remove(&position);
        }
        self.block_entities.insert(position, snapshot);
        true
    }

    pub fn block_entity(&self, position: BlockPosition) -> Option<&BlockEntitySnapshot> {
        self.block_entities.get(&position)
    }

    pub fn block_entity_count(&self) -> usize {
        self.block_entities.len()
    }

    pub fn chunk(&self, x: i32, z: i32) -> Option<&ChunkColumn> {
        self.chunks.get(&(x, z))
    }

    pub fn loaded_chunk_count(&self) -> usize {
        self.chunks.len()
    }

    pub fn block_state(&self, position: BlockPosition) -> Result<Option<i32>, ChunkDecodeError> {
        let Some(chunk) = self.chunks.get(&(position.chunk_x(), position.chunk_z())) else {
            return Ok(None);
        };
        chunk.block_state(position, self.min_y)
    }

    pub fn apply_block_update(
        &mut self,
        position: BlockPosition,
        state_id: i32,
    ) -> Result<bool, ChunkDecodeError> {
        let (applied, previous_state) = {
            let Some(chunk) = self
                .chunks
                .get_mut(&(position.chunk_x(), position.chunk_z()))
            else {
                return Ok(false);
            };
            let previous_state = chunk.block_state(position, self.min_y)?;
            let applied = chunk.set_block_state(position, self.min_y, state_id)?;
            (applied, previous_state)
        };
        let previous_shulker_block_id = previous_state.and_then(vanilla_block_id_from_state_id);
        let next_shulker_block_id = vanilla_block_id_from_state_id(state_id);
        let touches_shulker =
            previous_shulker_block_id.is_some() || next_shulker_block_id.is_some();
        if applied && touches_shulker && previous_shulker_block_id != next_shulker_block_id {
            // Facing changes within one color keep the same concrete Block
            // instance. A color change uses a different ShulkerBoxBlock, so
            // Vanilla removes the old BlockEntity and creates a new closed one
            // even though all 17 variants share BlockEntityType.SHULKER_BOX.
            self.shulker_animations.remove(&position);
            self.block_entities.remove(&position);
        }
        Ok(applied)
    }

    /// Apply a Shulker synced block event to a loaded Shulker block position.
    pub fn apply_shulker_block_action(
        &mut self,
        position: BlockPosition,
        event_type: u8,
        event_data: u8,
    ) -> bool {
        if event_type != 1
            || !self
                .block_state(position)
                .ok()
                .flatten()
                .is_some_and(is_shulker_block_state)
        {
            return false;
        }
        self.shulker_animations
            .entry(position)
            .or_default()
            .apply_synced_block_event(event_type, event_data)
    }

    /// Advance every tracked Shulker animation by one client block-entity tick.
    pub fn tick_shulker_animations(&mut self) {
        for animation in self.shulker_animations.values_mut() {
            animation.tick();
        }
    }

    pub fn shulker_animation(&self, position: BlockPosition) -> Option<ShulkerAnimation> {
        self.shulker_animations.get(&position).copied()
    }
}

const fn is_shulker_block_state(state_id: i32) -> bool {
    vanilla_block_id_from_state_id(state_id).is_some()
}

#[cfg(test)]
mod tests {
    use super::{BlockPosition, ChunkColumn, WorldState};

    fn one_section_bytes() -> Vec<u8> {
        let mut writer = crate::protocol::Writer::new();

        writer.i16(4096);
        // Single block-state palette: raw state ID 5, followed by an empty
        // packed-long array length as required by PacketByteBuf.readLongArray.
        writer.u8(0);
        writer.varint(5);
        writer.varint(0);
        // Single biome palette: raw biome ID 2 and an empty packed-long array.
        writer.u8(0);
        writer.varint(2);
        writer.varint(0);
        writer.into_inner()
    }

    #[test]
    fn negative_world_coordinates_map_to_the_correct_chunk_and_local_cell() {
        let position = BlockPosition::new(-1, -64, -17);
        assert_eq!(position.chunk_x(), -1);
        assert_eq!(position.chunk_z(), -2);
        assert_eq!(position.local_x(), 15);
        assert_eq!(position.local_z(), 15);
    }

    #[test]
    fn packed_block_positions_sign_extend_x_y_and_z() {
        fn pack(x: i32, y: i32, z: i32) -> i64 {
            ((x as i64 & 0x3ff_ffff) << 38) | ((z as i64 & 0x3ff_ffff) << 12) | (y as i64 & 0xfff)
        }

        let expected = BlockPosition::new(-12345, -61, 54321);
        assert_eq!(
            BlockPosition::from_packed(pack(expected.x, expected.y, expected.z)),
            expected
        );
    }

    #[test]
    fn world_lookup_and_server_updates_use_sparse_overrides() {
        let mut world = WorldState::new(-64, 16).unwrap();
        let chunk = ChunkColumn::decode(-1, 0, &one_section_bytes(), 1).unwrap();
        world.insert_chunk(chunk);

        let position = BlockPosition::new(-1, -64, 0);
        assert_eq!(world.block_state(position).unwrap(), Some(5));
        assert_eq!(world.loaded_chunk_count(), 1);

        assert!(world.apply_block_update(position, 42).unwrap());
        assert_eq!(world.block_state(position).unwrap(), Some(42));
        assert_eq!(world.chunk(-1, 0).unwrap().patched_block_count(), 1);

        assert!(world.apply_block_update(position, 5).unwrap());
        assert_eq!(world.block_state(position).unwrap(), Some(5));
        assert_eq!(world.chunk(-1, 0).unwrap().patched_block_count(), 0);
    }

    #[test]
    fn missing_chunks_and_out_of_dimension_y_are_unknown_not_air() {
        let world = WorldState::new(-64, 384).unwrap();
        assert_eq!(
            world.block_state(BlockPosition::new(0, 0, 0)).unwrap(),
            None
        );
    }

    #[test]
    fn unload_removes_chunk_from_world_index() {
        let mut world = WorldState::new(-64, 16).unwrap();
        world.insert_chunk(ChunkColumn::decode(0, 0, &one_section_bytes(), 1).unwrap());
        assert!(world.unload_chunk(0, 0));
        assert!(!world.unload_chunk(0, 0));
        assert_eq!(world.loaded_chunk_count(), 0);
    }
}
