//! Finding specific blocks in the loaded world, with exact positions.
//!
//! Navigation answers "how do I walk"; this answers "where is the thing I need".
//! The brain drives the loop — find a log, walk to it, mine it, find the next —
//! and this module is the eyes that report candidates, sorted so the nearest
//! one comes first. It never decides which candidate to take or sends a packet.
//!
//! The only primitive available is [`BlockView::block_state`], a point query.
//! There is no "list every loaded block" in the protocol client, so a scan is
//! explicitly bounded by a [`Bounds`] the caller supplies. That is deliberate:
//! an unbounded scan over a whole dimension would allocate and stall the client,
//! and a scan that silently stopped at a chunk edge would hide a perfectly good
//! target. The caller asks a volume; this reports everything matching inside it.
//!
//! Unloaded cells are skipped, not guessed. A scanned volume can overlap chunks
//! the server has not sent yet; reporting those as air would be fine for a
//! "find stone" query but wrong for "is this spot empty", so the rule is one and
//! the same: `None` means unknown and is never a candidate.

use crate::world::BlockView;

/// An inclusive box of block cells to scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub min: (i32, i32, i32),
    pub max: (i32, i32, i32),
}

impl Bounds {
    pub const fn new(min: (i32, i32, i32), max: (i32, i32, i32)) -> Self {
        Self { min, max }
    }

    /// A square on the horizontal plane around `centre`, with an explicit Y span.
    ///
    /// Resource scans are almost always "within N blocks horizontally, between
    /// these two Y levels", so this saves the caller from getting an axis wrong.
    pub const fn around(centre: (i32, i32, i32), radius_xz: i32, y_min: i32, y_max: i32) -> Self {
        let radius = if radius_xz < 0 { 0 } else { radius_xz };
        Self {
            min: (
                centre.0.saturating_sub(radius),
                y_min,
                centre.2.saturating_sub(radius),
            ),
            max: (
                centre.0.saturating_add(radius),
                y_max,
                centre.2.saturating_add(radius),
            ),
        }
    }

    /// Number of cells in the box, saturating at `u64::MAX`.
    ///
    /// A caller can use this to refuse an absurd query before it allocates.
    pub fn cell_count(&self) -> u64 {
        let span = |lo: i32, hi: i32| -> u64 {
            if lo > hi {
                0
            } else {
                (i64::from(hi) - i64::from(lo) + 1) as u64
            }
        };
        span(self.min.0, self.max.0)
            .saturating_mul(span(self.min.1, self.max.1))
            .saturating_mul(span(self.min.2, self.max.2))
    }
}

/// One matching block, with its exact cell and distance to the caller.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FoundBlock {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// The state id that matched, so the caller can tell which kind it found.
    pub state: i32,
    /// Squared horizontal distance to the origin, for cheap nearest-first order.
    ///
    /// Horizontal because navigation is on the ground plane: a tree whose trunk
    /// top is near the player is not closer than one whose base is near.
    pub distance_squared: f64,
}

impl FoundBlock {
    /// Exact block position, for reporting to the brain or aiming a goto.
    pub const fn pos(&self) -> (i32, i32, i32) {
        (self.x, self.y, self.z)
    }
}

/// One bounded scan with an explicit account of known and unknown cells.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanReport {
    /// Matching cells, sorted nearest-first.
    pub matches: Vec<FoundBlock>,
    /// Cells for which the client has an authoritative block state.
    pub known_cells: u64,
    /// Cells outside loaded/known world data. These are never treated as air.
    pub unknown_cells: u64,
}

/// Scan `bounds` for cells whose state satisfies `want`, nearest first.
///
/// `origin` is the player's position; the result is ordered by squared XZ
/// distance to it so `results.first()` is the nearest candidate. Empty or
/// inverted bounds return no results rather than panicking.
pub fn find<V: BlockView + ?Sized>(
    view: &V,
    bounds: Bounds,
    origin: (f64, f64, f64),
    want: impl Fn(i32) -> bool,
) -> Vec<FoundBlock> {
    // Keep the original fast path free of scan-accounting work. Only callers
    // that need completeness metadata should pay for the known/unknown counters.
    let mut found = Vec::new();
    for x in bounds.min.0..=bounds.max.0 {
        for y in bounds.min.1..=bounds.max.1 {
            for z in bounds.min.2..=bounds.max.2 {
                let Some(state) = view.block_state(x, y, z) else {
                    continue;
                };
                if !want(state) {
                    continue;
                }
                let dx = f64::from(x) - origin.0;
                let dz = f64::from(z) - origin.2;
                found.push(FoundBlock {
                    x,
                    y,
                    z,
                    state,
                    distance_squared: dx * dx + dz * dz,
                });
            }
        }
    }
    found.sort_by(|a, b| a.distance_squared.total_cmp(&b.distance_squared));
    found
}

fn scan_with_report<V: BlockView + ?Sized>(
    view: &V,
    bounds: Bounds,
    origin: (f64, f64, f64),
    want: impl Fn(i32) -> bool,
) -> ScanReport {
    let mut report = ScanReport {
        matches: Vec::new(),
        known_cells: 0,
        unknown_cells: 0,
    };
    for x in bounds.min.0..=bounds.max.0 {
        for y in bounds.min.1..=bounds.max.1 {
            for z in bounds.min.2..=bounds.max.2 {
                let Some(state) = view.block_state(x, y, z) else {
                    report.unknown_cells = report.unknown_cells.saturating_add(1);
                    continue;
                };
                report.known_cells = report.known_cells.saturating_add(1);
                if !want(state) {
                    continue;
                }
                let dx = f64::from(x) - origin.0;
                let dz = f64::from(z) - origin.2;
                report.matches.push(FoundBlock {
                    x,
                    y,
                    z,
                    state,
                    distance_squared: dx * dx + dz * dz,
                });
            }
        }
    }
    report
        .matches
        .sort_by(|a, b| a.distance_squared.total_cmp(&b.distance_squared));
    report
}

/// Find any of the exact state ids in `states`.
pub fn find_states<V: BlockView + ?Sized>(
    view: &V,
    bounds: Bounds,
    origin: (f64, f64, f64),
    states: &[i32],
) -> Vec<FoundBlock> {
    find(view, bounds, origin, |state| states.contains(&state))
}

/// Find states inside any inclusive `lo..=hi` range.
///
/// Connected blocks occupy a run of state ids — a chest is 2954..=2977 across
/// its facing/type/trapped combinations — so range matching is how a caller asks
/// for "any chest" without enumerating every variant.
pub fn find_ranges<V: BlockView + ?Sized>(
    view: &V,
    bounds: Bounds,
    origin: (f64, f64, f64),
    ranges: &[(i32, i32)],
) -> Vec<FoundBlock> {
    find(view, bounds, origin, |state| {
        ranges.iter().any(|&(lo, hi)| state >= lo && state <= hi)
    })
}

/// Find inclusive state ranges and report whether the requested volume was fully
/// known to the client. A zero-match, incomplete report is not proof of absence.
pub fn find_ranges_with_stats<V: BlockView + ?Sized>(
    view: &V,
    bounds: Bounds,
    origin: (f64, f64, f64),
    ranges: &[(i32, i32)],
) -> ScanReport {
    scan_with_report(view, bounds, origin, |state| {
        ranges.iter().any(|&(lo, hi)| state >= lo && state <= hi)
    })
}

/// The nearest candidate, if any. A thin alias for `results.first()` so callers
/// do not have to remember which end of the sorted list is closest.
pub fn closest(blocks: &[FoundBlock]) -> Option<FoundBlock> {
    blocks.first().copied()
}

#[cfg(test)]
mod tests {
    use super::{Bounds, closest, find, find_ranges, find_states};
    use crate::world::GridWorld;

    const STONE: i32 = 1;
    const DIRT: i32 = 3;
    /// `oak_slab[type=bottom]`.
    const SLAB: i32 = 11_164;

    fn world() -> GridWorld {
        GridWorld::new(-64, 384)
    }

    #[test]
    fn bounds_around_clamps_negative_radius_and_saturates_edges() {
        let boxed = Bounds::around((5, 70, -5), 2, 60, 80);
        assert_eq!(boxed.min, (3, 60, -7));
        assert_eq!(boxed.max, (7, 80, -3));
        let zero = Bounds::around((5, 70, 5), -9, 0, 0);
        assert_eq!(zero.min, (5, 0, 5));
        assert_eq!(zero.max, (5, 0, 5));
        let edge = Bounds::around((i32::MIN, 0, 0), 4, 0, 0);
        assert_eq!(edge.min.0, i32::MIN, "saturate, never wrap");
    }

    #[test]
    fn cell_count_counts_inclusive_cells_and_zero_for_inverted_bounds() {
        let boxed = Bounds::new((0, 0, 0), (1, 2, 3));
        assert_eq!(boxed.cell_count(), 2 * 3 * 4);
        let inverted = Bounds::new((2, 0, 0), (0, 0, 0));
        assert_eq!(inverted.cell_count(), 0);
    }

    #[test]
    fn range_scan_report_counts_known_and_unknown_cells_separately() {
        let mut world = world();
        world.set(1, 64, 0, STONE);
        world.mark_unloaded(0, 64, 0);
        let report = super::find_ranges_with_stats(
            &world,
            Bounds::new((-1, 64, -1), (1, 64, 1)),
            (0.5, 64.0, 0.5),
            &[(STONE, STONE)],
        );

        assert_eq!(report.matches.len(), 1);
        assert_eq!(report.matches[0].pos(), (1, 64, 0));
        assert_eq!(report.known_cells, 8);
        assert_eq!(report.unknown_cells, 1);
        assert_eq!(report.known_cells + report.unknown_cells, 9);
    }

    #[test]
    fn empty_scan_report_is_complete_only_when_every_cell_is_known() {
        let world = world();
        let report = super::find_ranges_with_stats(
            &world,
            Bounds::new((-1, 64, -1), (1, 64, 1)),
            (0.5, 64.0, 0.5),
            &[(STONE, STONE)],
        );
        assert!(report.matches.is_empty());
        assert_eq!(report.known_cells, 9);
        assert_eq!(report.unknown_cells, 0);
    }

    #[test]
    fn find_reports_exact_positions_nearest_first() {
        let mut world = world();
        world.set(5, 0, 0, STONE);
        world.set(1, 0, 0, STONE);
        world.set(3, 0, 0, STONE);
        let found = find(
            &world,
            Bounds::new((0, 0, 0), (6, 0, 0)),
            (0.5, 0.0, 0.5),
            |state| state == STONE,
        );
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].pos(), (1, 0, 0), "nearest comes first");
        assert_eq!(found[1].pos(), (3, 0, 0));
        assert_eq!(found[2].pos(), (5, 0, 0));
        assert_eq!(closest(&found).map(|block| block.pos()), Some((1, 0, 0)));
    }

    #[test]
    fn distance_is_horizontal_so_height_does_not_reorder_results() {
        let mut world = world();
        world.set(2, 40, 0, STONE);
        world.set(3, 0, 0, STONE);
        let found = find(
            &world,
            Bounds::new((0, 0, 0), (5, 40, 0)),
            (0.5, 0.0, 0.5),
            |state| state == STONE,
        );
        assert_eq!(found[0].pos(), (2, 40, 0), "x=2 beats x=3 even 40 high");
    }

    #[test]
    fn unloaded_cells_are_skipped_not_treated_as_a_match() {
        let mut world = world();
        world.set(1, 0, 0, STONE);
        world.mark_unloaded(2, 0, 0);
        // A zero state matches air, but the unloaded cell must not appear.
        let found = find(
            &world,
            Bounds::new((1, 0, 0), (2, 0, 0)),
            (0.0, 0.0, 0.0),
            |state| state == 0 || state == STONE,
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].pos(), (1, 0, 0));
    }

    #[test]
    fn find_states_matches_only_the_requested_ids() {
        let mut world = world();
        world.set(0, 0, 0, STONE);
        world.set(1, 0, 0, DIRT);
        world.set(2, 0, 0, SLAB);
        let found = find_states(
            &world,
            Bounds::new((0, 0, 0), (2, 0, 0)),
            (0.0, 0.0, 0.0),
            &[STONE, SLAB],
        );
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|block| block.state != DIRT));
    }

    #[test]
    fn find_ranges_matches_every_state_of_a_connected_block() {
        let mut world = world();
        // A chest's facing variants occupy a run of state ids.
        world.set(0, 0, 0, 2_954);
        world.set(1, 0, 0, 2_977);
        world.set(2, 0, 0, 3_100);
        let found = find_ranges(
            &world,
            Bounds::new((0, 0, 0), (3, 0, 0)),
            (0.0, 0.0, 0.0),
            &[(2_954, 2_977)],
        );
        assert_eq!(found.len(), 2, "both chest variants, not the unrelated id");
        assert!(found.iter().all(|block| block.state != 3_100));
    }

    #[test]
    fn empty_and_inverted_bounds_return_no_results() {
        let mut world = world();
        world.set(0, 0, 0, STONE);
        let inverted = Bounds::new((5, 0, 0), (1, 0, 0));
        assert!(find(&world, inverted, (0.0, 0.0, 0.0), |_| true).is_empty());
        assert!(closest(&[]).is_none());
    }

    #[test]
    fn a_scan_respects_the_volume_it_was_given() {
        let mut world = world();
        world.set(0, 0, 0, STONE);
        world.set(10, 0, 0, STONE);
        let found = find_states(
            &world,
            Bounds::around((0, 0, 0), 2, 0, 0),
            (0.5, 0.0, 0.5),
            &[STONE],
        );
        assert_eq!(found.len(), 1, "the block ten cells away is out of range");
        assert_eq!(found[0].pos(), (0, 0, 0));
    }
}
