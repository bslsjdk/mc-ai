//! Adapter between the protocol/runtime world and the independent navigation crate.
//!
//! The navigation crate intentionally knows nothing about packets or ClientRuntime.
//! These local newtypes bridge the two crates without adding a reverse dependency
//! from mcagent-nav to mcagent-core.

use mcagent_core::world::{
    chunk::ChunkDecodeError,
    runtime::{ClientWorld, ClientWorldError},
    state::{BlockPosition, WorldState},
};
use mcagent_nav::bridge::{BlockSource, Snapshot};

/// A fallible block source backed by the currently loaded ClientWorld.
pub struct ClientWorldSource<'a> {
    world: &'a ClientWorld,
}

impl<'a> ClientWorldSource<'a> {
    pub const fn new(world: &'a ClientWorld) -> Self {
        Self { world }
    }
}

impl BlockSource for ClientWorldSource<'_> {
    type Error = ClientWorldError;

    #[inline]
    fn state_at(&self, x: i32, y: i32, z: i32) -> Result<Option<i32>, Self::Error> {
        self.world.block_state(BlockPosition::new(x, y, z))
    }

    #[inline]
    fn shulker_animation_progress(&self, x: i32, y: i32, z: i32) -> Option<f32> {
        self.world
            .shulker_outline_progress(BlockPosition::new(x, y, z))
    }
}

/// A fallible block source backed by a dimension's loaded WorldState.
pub struct WorldStateSource<'a> {
    world: &'a WorldState,
}

impl<'a> WorldStateSource<'a> {
    pub const fn new(world: &'a WorldState) -> Self {
        Self { world }
    }
}

impl BlockSource for WorldStateSource<'_> {
    type Error = ChunkDecodeError;

    #[inline]
    fn state_at(&self, x: i32, y: i32, z: i32) -> Result<Option<i32>, Self::Error> {
        self.world.block_state(BlockPosition::new(x, y, z))
    }
}

/// Maximum cell count for the convenience route snapshot. A 262,144-cell cap
/// prevents an accidental full-dimension copy from allocating hundreds of MiB.
pub const MAX_ROUTE_SNAPSHOT_CELLS: u64 = 262_144;

/// Bounds of a snapshot, inclusive on all three axes.
pub type SnapshotBounds = ((i32, i32, i32), (i32, i32, i32));

/// Compute route bounds using separate horizontal and vertical margins.
///
/// Horizontal expansion applies to X/Z, vertical expansion applies to Y. Negative
/// margins are clamped to zero and arithmetic saturates at the coordinate limits.
pub fn route_snapshot_bounds(
    from: (i32, i32, i32),
    to: (i32, i32, i32),
    horizontal_margin: i32,
    vertical_margin: i32,
) -> SnapshotBounds {
    let horizontal = horizontal_margin.max(0);
    let vertical = vertical_margin.max(0);
    (
        (
            from.0.min(to.0).saturating_sub(horizontal),
            from.1.min(to.1).saturating_sub(vertical),
            from.2.min(to.2).saturating_sub(horizontal),
        ),
        (
            from.0.max(to.0).saturating_add(horizontal),
            from.1.max(to.1).saturating_add(vertical),
            from.2.max(to.2).saturating_add(horizontal),
        ),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotError {
    InvalidBounds,
    TooManyCells { requested: u64, limit: u64 },
}

fn snapshot_cell_count(bounds: SnapshotBounds) -> Result<u64, SnapshotError> {
    let (min, max) = bounds;
    let extent = |lo: i32, hi: i32| -> Result<u128, SnapshotError> {
        if lo > hi {
            return Err(SnapshotError::InvalidBounds);
        }
        Ok((i64::from(hi) - i64::from(lo) + 1) as u128)
    };
    let cells = extent(min.0, max.0)? * extent(min.1, max.1)? * extent(min.2, max.2)?;
    Ok(u64::try_from(cells).unwrap_or(u64::MAX))
}

/// Copy a bounded route region from a ClientWorld into an owned navigation view.
///
/// Unloaded cells and decode errors remain absent from the snapshot, so the
/// planner treats them as unknown rather than as air. Callers should keep the
/// vertical margin narrow; the snapshot is intentionally explicit and bounded.
pub fn snapshot_client_route(
    world: &ClientWorld,
    from: (i32, i32, i32),
    to: (i32, i32, i32),
    horizontal_margin: i32,
    vertical_margin: i32,
) -> Result<Snapshot, SnapshotError> {
    let bounds = route_snapshot_bounds(from, to, horizontal_margin, vertical_margin);
    let count = snapshot_cell_count(bounds)?;
    if count > MAX_ROUTE_SNAPSHOT_CELLS {
        return Err(SnapshotError::TooManyCells {
            requested: count,
            limit: MAX_ROUTE_SNAPSHOT_CELLS,
        });
    }
    let source = ClientWorldSource::new(world);
    Ok(Snapshot::from_source(&source, bounds.0, bounds.1))
}

/// Copy a bounded route region from an already selected dimension WorldState.
pub fn snapshot_world_state_route(
    world: &WorldState,
    from: (i32, i32, i32),
    to: (i32, i32, i32),
    horizontal_margin: i32,
    vertical_margin: i32,
) -> Result<Snapshot, SnapshotError> {
    let bounds = route_snapshot_bounds(from, to, horizontal_margin, vertical_margin);
    let count = snapshot_cell_count(bounds)?;
    if count > MAX_ROUTE_SNAPSHOT_CELLS {
        return Err(SnapshotError::TooManyCells {
            requested: count,
            limit: MAX_ROUTE_SNAPSHOT_CELLS,
        });
    }
    let source = WorldStateSource::new(world);
    Ok(Snapshot::from_source(&source, bounds.0, bounds.1))
}

#[cfg(test)]
mod tests {
    use mcagent_core::world::{
        chunk::ChunkDecodeError,
        runtime::ClientWorld,
        state::{BlockPosition, ChunkColumn, WorldState},
    };
    use mcagent_nav::{
        BlockView,
        bridge::{BlockSource, SourceView},
    };

    use super::{
        ClientWorldSource, MAX_ROUTE_SNAPSHOT_CELLS, SnapshotError, WorldStateSource,
        route_snapshot_bounds, snapshot_client_route, snapshot_world_state_route,
    };

    fn one_section_bytes() -> Vec<u8> {
        let mut writer = mcagent_core::protocol::Writer::new();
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
    fn world_state_source_reads_loaded_sections_and_preserves_unloaded_chunks() {
        let mut world = WorldState::new(-64, 16).unwrap();
        let chunk = ChunkColumn::decode(0, 0, &one_section_bytes(), 1).unwrap();
        world.insert_chunk(chunk);
        let source = WorldStateSource::new(&world);
        assert_eq!(source.state_at(0, -64, 0).unwrap(), Some(5));
        assert_eq!(source.state_at(16, -64, 0).unwrap(), None);
    }

    #[test]
    fn client_world_source_keeps_missing_dimension_and_chunk_as_unloaded() {
        let world = ClientWorld::new();
        let source = ClientWorldSource::new(&world);
        assert_eq!(source.state_at(0, 0, 0).unwrap(), None);
    }

    #[test]
    fn source_view_turns_decode_errors_into_unloaded_cells() {
        struct Broken;
        impl BlockSource for Broken {
            type Error = ChunkDecodeError;

            fn state_at(&self, _x: i32, _y: i32, _z: i32) -> Result<Option<i32>, Self::Error> {
                Err(ChunkDecodeError::InvalidVarInt(-1))
            }
        }
        let view = SourceView::new(&Broken);
        assert_eq!(view.block_state(0, 0, 0), None);
    }

    #[test]
    fn route_snapshot_bounds_use_independent_horizontal_and_vertical_margins() {
        assert_eq!(
            route_snapshot_bounds((2, -60, 4), (10, 8, -6), 3, 2),
            ((-1, -62, -9), (13, 10, 7))
        );
    }

    #[test]
    fn client_route_snapshot_is_bounded_and_fails_closed() {
        let world = ClientWorld::new();
        let snapshot = snapshot_client_route(&world, (0, 0, 0), (4, 0, 0), 2, 1).unwrap();
        assert!(snapshot.is_empty());
        assert_eq!(snapshot.block_state(0, 0, 0), None);

        let error = snapshot_client_route(
            &world,
            (i32::MIN, i32::MIN, i32::MIN),
            (i32::MAX, i32::MAX, i32::MAX),
            0,
            0,
        )
        .unwrap_err();
        assert_eq!(
            error,
            SnapshotError::TooManyCells {
                requested: u64::MAX,
                limit: MAX_ROUTE_SNAPSHOT_CELLS
            }
        );
    }

    #[test]
    fn world_state_route_snapshot_copies_the_loaded_floor() {
        let mut world = WorldState::new(-64, 16).unwrap();
        world.insert_chunk(ChunkColumn::decode(0, 0, &one_section_bytes(), 1).unwrap());
        let snapshot = snapshot_world_state_route(&world, (0, -64, 0), (2, -64, 0), 1, 0).unwrap();
        assert_eq!(snapshot.block_state(0, -64, 0), Some(5));
        assert_eq!(
            snapshot.block_state(16, -64, 0),
            None,
            "outside the route bounds is unknown"
        );
        assert_eq!(
            world.block_state(BlockPosition::new(0, -64, 0)).unwrap(),
            Some(5)
        );
    }
}
