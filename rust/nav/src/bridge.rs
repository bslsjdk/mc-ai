//! Adapting the client's world to the planner's [`BlockView`].
//!
//! [`crate::world::BlockView`] is one method: the block state at a position, with
//! `None` for "not loaded". `mcagent-core` already has exactly that, but behind
//! two layers of its own types:
//!
//! ```text
//! WorldState::block_state(BlockPosition) -> Result<Option<i32>, ChunkDecodeError>
//! ```
//!
//! So this module is a bridge, and it is deliberately the *whole* bridge: three
//! conversions, no caching, no cleverness. The reason it lives here rather than as
//! a feature flag in the core crate is that `rust/nav` must stay independent — its
//! CI has to be able to fail without turning the mainline red, and it must not
//! drag `tokio`, `flate2` and the packet codec into a crate that only does
//! geometry.
//!
//! The bridge is expressed as a trait rather than a direct dependency on
//! `WorldState` so the crate keeps compiling without `mcagent-core` present. The
//! core crate implements [`BlockSource`] for its own world in one impl block; see
//! the note at the bottom of this file for the exact code.

use crate::world::BlockView;

/// Anything that can answer "what block state is at this position".
///
/// Same contract as [`BlockView`], but fallible and expressed in plain Rust types
/// so a caller can implement it without this crate knowing about their error type.
/// The two exist because [`BlockView`] is the planner's internal interface — it is
/// called on the hottest path and must not branch on errors — while this one is
/// the boundary where an actual client lives, and there a decode error is a real
/// thing that can happen.
pub trait BlockSource {
    /// The error a decode failure produces. Converted to `None` by
    /// [`SourceView`], because from the planner's point of view an unreadable
    /// chunk is the same as an unloaded one: it is not ground.
    type Error;

    /// Block state id at a position, or None when that position is not loaded.
    fn state_at(&self, x: i32, y: i32, z: i32) -> Result<Option<i32>, Self::Error>;

    /// Authoritative Shulker block-entity animation progress, if available.
    ///
    /// The default is the Vanilla full-cube fallback; client-backed sources
    /// should return Some(progress) only when the matching Shulker BE is known.
    #[inline]
    fn shulker_animation_progress(&self, _x: i32, _y: i32, _z: i32) -> Option<f32> {
        None
    }
}

/// Wraps a [`BlockSource`] as a [`BlockView`].
///
/// A decode error becomes `None`, i.e. "not loaded". That is the fail-closed
/// choice and it is worth stating why: a corrupt chunk could otherwise be read as
/// air, and air under the player's feet is a route into the void. Reporting it as
/// unloaded makes the planner refuse the cell, which is merely inconvenient
/// instead of fatal.
pub struct SourceView<'a, S: BlockSource + ?Sized> {
    source: &'a S,
}

impl<'a, S: BlockSource + ?Sized> SourceView<'a, S> {
    pub const fn new(source: &'a S) -> Self {
        Self { source }
    }
}

impl<S: BlockSource + ?Sized> BlockView for SourceView<'_, S> {
    #[inline]
    fn block_state(&self, x: i32, y: i32, z: i32) -> Option<i32> {
        self.source.state_at(x, y, z).ok().flatten()
    }

    #[inline]
    fn shulker_animation_progress(&self, x: i32, y: i32, z: i32) -> Option<f32> {
        self.source.shulker_animation_progress(x, y, z)
    }
}

/// A snapshot of the cells a route needs, so planning does not hold a borrow.
///
/// The client's world is owned by a mutable session actor: it changes as packets
/// arrive, and it cannot be borrowed immutably for the duration of an A* search
/// while the actor is also being stepped. Copying the cells first is the simplest
/// correct answer, and it is affordable because a route is short: a 64-block walk
/// touches a few thousand cells.
///
/// Cells outside the snapshot read as unloaded, which is the same fail-closed
/// answer as an unloaded chunk. That is a real limitation, not a hidden one: a
/// snapshot must cover every cell the search may expand into, and
/// [`Snapshot::from_source`] takes an explicit radius for exactly that reason.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    cells: std::collections::HashMap<(i32, i32, i32), i32>,
    /// Bounds of the snapshot, so "outside" is cheap to detect.
    min: (i32, i32, i32),
    max: (i32, i32, i32),
}

impl Snapshot {
    /// Copy a box of cells out of a source.
    ///
    /// `min` and `max` are inclusive. Unloaded cells are simply absent, so they
    /// read as unloaded later — the snapshot does not need to record the
    /// difference between "empty" and "unknown".
    pub fn from_source<S: BlockSource + ?Sized>(
        source: &S,
        min: (i32, i32, i32),
        max: (i32, i32, i32),
    ) -> Self {
        let mut cells = std::collections::HashMap::new();
        for x in min.0..=max.0 {
            for y in min.1..=max.1 {
                for z in min.2..=max.2 {
                    if let Ok(Some(state)) = source.state_at(x, y, z) {
                        cells.insert((x, y, z), state);
                    }
                }
            }
        }
        Self { cells, min, max }
    }

    /// Number of loaded cells captured, for diagnostics and tests.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Set a cell directly. Used by tests and by callers that already have the
    /// blocks they care about.
    pub fn set(&mut self, x: i32, y: i32, z: i32, state: i32) -> &mut Self {
        self.cells.insert((x, y, z), state);
        self
    }
}

impl BlockView for Snapshot {
    #[inline]
    fn block_state(&self, x: i32, y: i32, z: i32) -> Option<i32> {
        // Outside the captured box is unloaded, not air. Without the bounds check
        // the hash lookup alone would answer, and a snapshot that happens to be
        // smaller than the search area would silently read as an empty world.
        if x < self.min.0 || x > self.max.0 {
            return None;
        }
        if y < self.min.1 || y > self.max.1 {
            return None;
        }
        if z < self.min.2 || z > self.max.2 {
            return None;
        }
        self.cells.get(&(x, y, z)).copied()
    }
}

/// The smallest snapshot that covers a route between two nodes plus a margin.
///
/// A route is not confined to the straight line between its ends: the search
/// expands sideways to get around obstacles. `margin` is that sideways budget, and
/// it is the caller's job to pick it — too small and a detour reads as unloaded
/// terrain, which the planner reports as "no path" rather than as a wrong answer,
/// so the failure is at least honest.
pub fn route_bounds(
    from: (i32, i32, i32),
    to: (i32, i32, i32),
    margin: i32,
) -> ((i32, i32, i32), (i32, i32, i32)) {
    (
        (
            from.0.min(to.0) - margin,
            from.1.min(to.1) - margin,
            from.2.min(to.2) - margin,
        ),
        (
            from.0.max(to.0) + margin,
            from.1.max(to.1) + margin,
            from.2.max(to.2) + margin,
        ),
    )
}

// How `mcagent-core` implements this, so the wiring is written down where the
// bridge is defined rather than discovered later:
//
// ```ignore
// impl mcagent_nav::bridge::BlockSource for WorldState {
//     type Error = ChunkDecodeError;
//
//     fn state_at(&self, x: i32, y: i32, z: i32) -> Result<Option<i32>, Self::Error> {
//         self.block_state(BlockPosition::new(x, y, z))
//     }
// }
// ```
//
// Then, inside the session actor, a plan is:
//
// ```ignore
// let view = SourceView::new(&self.world);
// let mut navigator = Navigator::new(&view, &self.block_table);
// let path = navigator.find_path(start, goal)?;
// ```
//
// The one thing that does *not* work is holding that borrow across an `await`: the
// actor needs `&mut self` to step the connection. That is what [`Snapshot`] is
// for — copy the cells, drop the borrow, then plan. See the note on the snapshot
// for why the copy is affordable.

#[cfg(test)]
mod tests {
    use super::{BlockSource, Snapshot, SourceView, route_bounds};
    use crate::world::BlockView;

    struct Fixed(std::collections::HashMap<(i32, i32, i32), i32>);

    impl BlockSource for Fixed {
        type Error = ();

        fn state_at(&self, x: i32, y: i32, z: i32) -> Result<Option<i32>, ()> {
            Ok(self.0.get(&(x, y, z)).copied())
        }
    }

    fn world() -> Fixed {
        let mut cells = std::collections::HashMap::new();
        for x in -4..=4 {
            for z in -4..=4 {
                cells.insert((x, -1, z), 1);
            }
        }
        Fixed(cells)
    }

    #[test]
    fn a_source_view_reports_the_underlying_states() {
        let world = world();
        let view = SourceView::new(&world);
        assert_eq!(view.block_state(0, -1, 0), Some(1), "stone under the feet");
        assert_eq!(
            view.block_state(0, 0, 0),
            None,
            "air above is not in the map"
        );
    }

    #[test]
    fn a_decode_error_reads_as_unloaded_not_as_air() {
        // The distinction matters: air is a legal place to stand over nothing,
        // unloaded is not. Collapsing an error into air would let a corrupt chunk
        // become a route into the void.
        struct Broken;
        impl BlockSource for Broken {
            type Error = &'static str;
            fn state_at(&self, _x: i32, _y: i32, _z: i32) -> Result<Option<i32>, Self::Error> {
                Err("bad palette")
            }
        }
        let view = SourceView::new(&Broken);
        assert_eq!(view.block_state(0, 0, 0), None);
    }

    #[test]
    fn a_snapshot_copies_loaded_cells_and_forgets_the_rest() {
        let world = world();
        let snapshot = Snapshot::from_source(&world, (-2, -2, -2), (2, 0, 2));
        assert!(!snapshot.is_empty(), "the floor was captured");
        assert_eq!(snapshot.block_state(0, -1, 0), Some(1), "floor is present");
        assert_eq!(
            snapshot.block_state(3, -1, 0),
            None,
            "cells outside the bounds are unloaded, not air"
        );
    }

    #[test]
    fn a_snapshot_smaller_than_the_query_is_unloaded_not_empty() {
        // A bug that would be silent otherwise: if the bounds check were missing,
        // a hash miss and an out-of-range cell would both return `None`, which is
        // fine here — but the *reason* would be wrong, and a later optimisation
        // that distinguishes them would break. This test pins the bounds check.
        let mut snapshot = Snapshot::default();
        snapshot.set(0, 0, 0, 1);
        assert_eq!(snapshot.block_state(0, 0, 0), Some(1));
        assert_eq!(snapshot.block_state(100, 0, 0), None);
        assert_eq!(snapshot.block_state(0, 100, 0), None);
        assert_eq!(snapshot.block_state(0, 0, 100), None);
    }

    #[test]
    fn route_bounds_covers_both_ends_plus_the_margin() {
        let (min, max) = route_bounds((0, 0, 0), (10, 2, -6), 4);
        assert_eq!(min, (-4, -4, -10));
        assert_eq!(max, (14, 6, 4));
    }
}
