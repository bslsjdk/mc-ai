//! Block access for movement: one method, explicit "not loaded" semantics.
//!
//! The client only knows what the server has sent. A missing chunk is *not* air:
//! treating it as air lets a planner route the bot off the edge of loaded terrain
//! and into the void, and treating it as solid hides genuine paths. So the trait
//! reports `None` and every consumer here fails closed on it.

use std::collections::{HashMap, HashSet};

use crate::blocks::{BlockInfo, BlockTable};

/// Reads the raw 1.21.1 block state id at a position.
///
/// `None` means the position is not loaded (or the client has no dimension yet),
/// which is never treated as walkable.
pub trait BlockView {
    fn block_state(&self, x: i32, y: i32, z: i32) -> Option<i32>;

    /// Current Shulker block-entity animation progress at a loaded position.
    ///
    /// None means no authoritative Shulker block-entity context is available;
    /// Vanilla then uses the full-cube outline fallback. Some(0.0) is a known
    /// closed Shulker block entity, while Some(1.0) is fully opened.
    #[inline]
    fn shulker_animation_progress(&self, _x: i32, _y: i32, _z: i32) -> Option<f32> {
        None
    }
}

/// Convenience: semantics at a position, or `None` when unloaded.
#[inline]
pub fn info_at<V: BlockView + ?Sized>(
    view: &V,
    table: &BlockTable,
    x: i32,
    y: i32,
    z: i32,
) -> Option<BlockInfo> {
    view.block_state(x, y, z).map(|state| table.info(state))
}

/// Solid test that fails closed: unloaded geometry blocks movement.
#[inline]
pub fn solid_at<V: BlockView + ?Sized>(
    view: &V,
    table: &BlockTable,
    x: i32,
    y: i32,
    z: i32,
) -> bool {
    match view.block_state(x, y, z) {
        Some(state) => table.is_solid(state),
        None => true,
    }
}

/// The vanilla player box is 0.6 x 1.8, so a standing player always occupies the
/// feet block and the one above it. A one-block gap is never enough.
pub const PLAYER_BLOCK_HEIGHT: i32 = 2;

/// A plain in-memory world, used by tests and by the RCON-driven integration
/// probes where terrain is placed by command instead of streamed as chunks.
#[derive(Debug, Default, Clone)]
pub struct GridWorld {
    blocks: HashMap<(i32, i32, i32), i32>,
    /// Positions explicitly marked unloaded, to test the fail-closed paths.
    /// A set, not a Vec: `block_state` is called hundreds of thousands of times
    /// in a single A* search, and a linear `Vec::contains` per call turned a
    /// barrier-crossing no-path search into tens of seconds.
    unloaded: HashSet<(i32, i32, i32)>,
    pub min_y: i32,
    pub height: i32,
}

impl GridWorld {
    pub fn new(min_y: i32, height: i32) -> Self {
        Self {
            blocks: HashMap::new(),
            unloaded: HashSet::new(),
            min_y,
            height,
        }
    }

    pub fn set(&mut self, x: i32, y: i32, z: i32, state: i32) -> &mut Self {
        self.blocks.insert((x, y, z), state);
        self
    }

    /// Fill an inclusive box with one state id.
    pub fn fill(&mut self, from: (i32, i32, i32), to: (i32, i32, i32), state: i32) -> &mut Self {
        for x in from.0.min(to.0)..=from.0.max(to.0) {
            for y in from.1.min(to.1)..=from.1.max(to.1) {
                for z in from.2.min(to.2)..=from.2.max(to.2) {
                    self.blocks.insert((x, y, z), state);
                }
            }
        }
        self
    }

    /// Mark a column as not loaded so the fail-closed behaviour can be asserted.
    pub fn mark_unloaded(&mut self, x: i32, y: i32, z: i32) -> &mut Self {
        self.unloaded.insert((x, y, z));
        self
    }

    /// Undo [`Self::mark_unloaded`]: the chunk arrived, the cells are readable.
    pub fn mark_loaded(&mut self, x: i32, y: i32, z: i32) -> &mut Self {
        self.unloaded.remove(&(x, y, z));
        self
    }

    /// Fill everything below `y` with stone and leave the rest as air, which is
    /// the shape most navigation tests want.
    pub fn flat(&mut self, ground_y: i32, stone: i32) -> &mut Self {
        for x in -64..=64 {
            for z in -64..=64 {
                for y in self.min_y..ground_y {
                    self.blocks.insert((x, y, z), stone);
                }
            }
        }
        self
    }
}

impl BlockView for GridWorld {
    fn block_state(&self, x: i32, y: i32, z: i32) -> Option<i32> {
        if self.unloaded.contains(&(x, y, z)) {
            return None;
        }
        if y < self.min_y || y >= self.min_y + self.height {
            return None;
        }
        Some(*self.blocks.get(&(x, y, z)).unwrap_or(&0))
    }
}
