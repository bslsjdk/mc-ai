//! Collision checks for *changing* the world, not for walking through it.
//!
//! [`crate::physics`] answers "can the player move there". Placing and breaking a
//! block asks a different question, and getting it wrong is not a pathing bug but a
//! lost block or a trapped player:
//!
//! * **Placing into the player** is refused by the server, so the client has to know
//!   before it sends. A failed placement burns a tick, and a bot retrying a blocked
//!   placement looks exactly like a bot that is stuck.
//! * **The player is 1.8 tall**, so the cell above the feet is part of the body. A
//!   bottom slab in the head cell is only half a block and still collides, which a
//!   "is it a full cube" test misses entirely.
//! * **A tall collider in the cell below still reaches up.** A fence is 1.5 blocks
//!   and is owned by its own cell, so a fence under the feet intersects the body.
//! * **Breaking the block under the feet** is legal and drops the player. That is a
//!   fact the caller must be told, not refused: the fall is often the point, but the
//!   route it was walking is now invalid.
//!
//! Everything here is a pure function of a [`BlockView`], a [`BlockTable`] and the
//! player box, so it can be tested without a server and consulted by the agent's
//! tool layer before it sends a packet. The rule everywhere is fail closed: unknown
//! terrain is not air, and an unanswerable question is a refusal with a reason.

use crate::blocks::{BlockTable, ShapeBox};
use crate::physics::{Aabb, PLAYER_HEIGHT, PLAYER_WIDTH};
use crate::world::BlockView;

/// How close a surface has to be to the feet to count as standing on it.
///
/// The same tolerance [`crate::physics`] uses for `on_ground`, so "the player is
/// supported" means one thing in this crate rather than two.
pub const SUPPORT_TOLERANCE: f64 = 1.0e-3;

/// Why a world change was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The cell is not loaded, so nothing can be said about it.
    Unloaded,
    /// The new geometry would intersect the player's own box.
    WouldTrapPlayer,
    /// The cell already holds a block that is not the one being placed.
    AlreadyOccupied,
    /// Nothing with collision would be left under the feet.
    WouldDropPlayer,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Unloaded => "the cell is not loaded",
            Self::WouldTrapPlayer => "the block would intersect the player",
            Self::AlreadyOccupied => "the cell is already occupied",
            Self::WouldDropPlayer => "nothing would be left under the player",
        })
    }
}

/// The answer to "may this block go into this cell".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// The cell that was asked about.
    pub at: (i32, i32, i32),
    /// True when the caller may send the placement.
    pub allowed: bool,
    /// The reason it is refused, or `None` when allowed.
    pub refusal: Option<Refusal>,
}

impl Placement {
    fn refused(at: (i32, i32, i32), reason: Refusal) -> Self {
        Self {
            at,
            allowed: false,
            refusal: Some(reason),
        }
    }

    fn allowed(at: (i32, i32, i32)) -> Self {
        Self {
            at,
            allowed: true,
            refusal: None,
        }
    }
}

/// The player's collision box at `position`, where `position` is the feet.
///
/// Exposed so callers ask the same question this module asks instead of
/// re-deriving 0.6 x 1.8 somewhere else and drifting away from it.
#[inline]
pub fn player_box(position: [f64; 3]) -> Aabb {
    Aabb::at(
        position[0],
        position[1],
        position[2],
        PLAYER_WIDTH,
        PLAYER_HEIGHT,
    )
}

/// The world box of one collision piece of a block at `cell`.
///
/// Boxes are stored relative to the block corner in 1/32 units and are allowed to
/// leave the block, so this adds the cell origin and converts.
#[inline]
pub fn piece_box(cell: (i32, i32, i32), piece: ShapeBox) -> Aabb {
    Aabb {
        min_x: f64::from(cell.0) + piece.min(0),
        min_y: f64::from(cell.1) + piece.min(1),
        min_z: f64::from(cell.2) + piece.min(2),
        max_x: f64::from(cell.0) + piece.max(0),
        max_y: f64::from(cell.1) + piece.max(1),
        max_z: f64::from(cell.2) + piece.max(2),
    }
}

/// True when any collision box of `state` at `cell` intersects `body`.
///
/// This takes a state id rather than a view, so it cannot tell "air" from "not
/// loaded". Callers that need that distinction go through [`can_place`] or
/// [`standing_still_valid`], which read the view.
pub fn state_hits(table: &BlockTable, state: i32, cell: (i32, i32, i32), body: Aabb) -> bool {
    table
        .shape(state)
        .iter()
        .any(|piece| piece_box(cell, *piece).intersects(&body))
}

/// True when the block at `cell` is part of the surface the feet rest on.
///
/// "Part of the surface" is the honest test: a piece supports the player when its
/// top is at the feet height *and* it overlaps the footprint horizontally. That is
/// why a bottom slab in the feet cell counts (its top is at `y + 0.5` and the feet
/// are at `y + 0.5`), while a top slab in the same cell does not (its top is at
/// `y + 1`). Index arithmetic cannot answer this; only the boxes can.
pub fn cell_supports(
    table: &BlockTable,
    state: i32,
    cell: (i32, i32, i32),
    position: [f64; 3],
) -> bool {
    let half = PLAYER_WIDTH / 2.0;
    let foot_min_x = position[0] - half;
    let foot_max_x = position[0] + half;
    let foot_min_z = position[2] - half;
    let foot_max_z = position[2] + half;
    table.shape(state).iter().any(|piece| {
        let piece = piece_box(cell, *piece);
        let top_at_feet = (piece.max_y - position[1]).abs() <= SUPPORT_TOLERANCE;
        let overlaps = piece.max_x > foot_min_x
            && piece.min_x < foot_max_x
            && piece.max_z > foot_min_z
            && piece.min_z < foot_max_z;
        top_at_feet && overlaps
    })
}

/// Check whether `state` may be placed into `cell` without trapping the player.
///
/// `position` is the player's feet, and `state` is the block being placed, because
/// whether a cell is free depends on the shape being put there: a bottom slab fits
/// where a full block would not.
///
/// The order of the checks is deliberate. Loading first, because nothing else is
/// answerable without it. Then the player box, because that is the refusal a caller
/// can actually fix by moving. Then occupancy, which is a caller bug rather than a
/// world condition. A cell holding exactly the state being placed is allowed: that
/// is a no-op, not a conflict.
pub fn can_place<V: BlockView + ?Sized>(
    world: &V,
    table: &BlockTable,
    position: [f64; 3],
    cell: (i32, i32, i32),
    state: i32,
) -> Placement {
    let Some(current) = world.block_state(cell.0, cell.1, cell.2) else {
        return Placement::refused(cell, Refusal::Unloaded);
    };

    if state_hits(table, state, cell, player_box(position)) {
        return Placement::refused(cell, Refusal::WouldTrapPlayer);
    }

    // "Occupied" is a question about collision, not about the id being non-zero:
    // grass, torches and water are all replaceable and all have an id. A cell whose
    // current block has no collision boxes is free.
    if current != state && !table.shape(current).is_empty() {
        return Placement::refused(cell, Refusal::AlreadyOccupied);
    }

    Placement::allowed(cell)
}

/// What breaking a cell would mean for a player at `position`.
///
/// Breaking is far less restricted than placing — vanilla lets a player mine the
/// block they are standing on, and the fall is the point. So this reports facts
/// rather than a verdict, and the caller decides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BreakCheck {
    /// The cell that was asked about.
    pub at: (i32, i32, i32),
    /// False when the cell is not loaded.
    pub loaded: bool,
    /// True when the cell holds something that takes time to break.
    pub breakable: bool,
    /// Hardness in seconds, or `None` when the block cannot be broken.
    pub hardness: Option<f32>,
    /// True when this cell is part of the surface the player is standing on.
    ///
    /// Not a refusal. It is the warning that matters: break it and the player
    /// falls, and any route being walked was planned from a position that is about
    /// to stop existing.
    pub removes_floor: bool,
}

/// Inspect a break target without deciding for the caller.
pub fn check_break<V: BlockView + ?Sized>(
    world: &V,
    table: &BlockTable,
    position: [f64; 3],
    cell: (i32, i32, i32),
) -> BreakCheck {
    let Some(state) = world.block_state(cell.0, cell.1, cell.2) else {
        return BreakCheck {
            at: cell,
            loaded: false,
            breakable: false,
            hardness: None,
            removes_floor: false,
        };
    };
    let info = table.info(state);
    BreakCheck {
        at: cell,
        loaded: true,
        breakable: state != 0 && info.hardness().is_some(),
        hardness: info.hardness(),
        removes_floor: cell_supports(table, state, cell, position),
    }
}

/// Whether the player's stance survives the current world.
///
/// This is the check that has to run *after* a break or a place, and the one that
/// is easiest to forget: a bot that mines the block it stands on and then plans a
/// route plans from a position it has already left.
///
/// Returns the reason the stance is gone, or `None` when the feet cell and the head
/// cell are both clear and something still holds the feet up.
pub fn standing_still_valid<V: BlockView + ?Sized>(
    world: &V,
    table: &BlockTable,
    position: [f64; 3],
) -> Option<Refusal> {
    let x = position[0].floor() as i32;
    let z = position[2].floor() as i32;
    let feet_y = feet_cell_y(position);
    let body = player_box(position);

    // Every cell the body touches, not just the two above the feet. Standing at
    // y = 0 that is cells 0 and 1, but standing on a slab at y = 0.5 the body reaches
    // 2.3 and cell 2 counts too. Assuming "feet cell plus one" would call that stance
    // valid with a block in the player's shoulders.
    let head_y = (body.max_y - 1.0e-9).floor() as i32;
    for y in feet_y..=head_y {
        let Some(state) = world.block_state(x, y, z) else {
            return Some(Refusal::Unloaded);
        };
        if state_hits(table, state, (x, y, z), body) {
            return Some(Refusal::WouldTrapPlayer);
        }
    }

    // The floor cell is checked for loading before anything else: an unloaded cell
    // is unknown, not empty, and reporting "you would fall" there would be a guess.
    let Some(below) = world.block_state(x, feet_y - 1, z) else {
        return Some(Refusal::Unloaded);
    };
    if cell_supports(table, below, (x, feet_y - 1, z), position) {
        return None;
    }
    // A slab under the feet is owned by the feet cell rather than the one below,
    // because its top *is* the feet height. Checking only `feet_y - 1` would call a
    // player standing on a slab unsupported, which is exactly the case the shape
    // table exists for.
    match world.block_state(x, feet_y, z) {
        Some(state) if cell_supports(table, state, (x, feet_y, z), position) => None,
        Some(_) => Some(Refusal::WouldDropPlayer),
        None => Some(Refusal::Unloaded),
    }
}

/// The cell the feet are in.
///
/// The epsilon keeps a feet position of exactly `0.0` in cell `0` rather than
/// letting float noise drop it to `-1`, which is the cell below and would make
/// every flat-ground stance look like it is floating.
#[inline]
fn feet_cell_y(position: [f64; 3]) -> i32 {
    (position[1] + 1.0e-9).floor() as i32
}

#[cfg(test)]
mod tests {
    use super::{
        Refusal, can_place, cell_supports, check_break, player_box, standing_still_valid,
        state_hits,
    };
    use crate::blocks::BlockTable;
    use crate::world::GridWorld;

    const STONE: i32 = 1;
    const AIR: i32 = 0;
    /// `oak_slab[type=bottom]`.
    const SLAB: i32 = 11_164;
    /// `oak_fence[east=false,north=false,south=false,west=false]`.
    const FENCE: i32 = 5_817;

    fn table() -> BlockTable {
        BlockTable::builtin().expect("embedded block table compiles")
    }

    fn world() -> GridWorld {
        let mut world = GridWorld::new(-64, 384);
        world.flat(0, STONE);
        world
    }

    #[test]
    fn a_player_box_is_the_vanilla_size() {
        let body = player_box([0.5, 0.0, 0.5]);
        assert!((body.max_x - body.min_x - 0.6).abs() < 1.0e-9, "0.6 wide");
        assert!((body.max_y - body.min_y - 1.8).abs() < 1.0e-9, "1.8 tall");
    }

    #[test]
    fn placing_a_block_into_the_players_own_cell_is_refused() {
        let table = table();
        let world = world();
        let placement = can_place(&world, &table, [0.5, 0.0, 0.5], (0, 0, 0), STONE);
        assert!(!placement.allowed);
        assert_eq!(placement.refusal, Some(Refusal::WouldTrapPlayer));
    }

    #[test]
    fn a_slab_at_head_height_is_a_trap_because_the_player_is_1_8_tall() {
        // The case a full-cube model gets wrong: a bottom slab reaches only y+0.5,
        // is not a cube, and still sits inside a 0..1.8 body.
        let table = table();
        let world = world();
        let placement = can_place(&world, &table, [0.5, 0.0, 0.5], (0, 1, 0), SLAB);
        assert_eq!(placement.refusal, Some(Refusal::WouldTrapPlayer));
    }

    #[test]
    fn a_block_one_cell_away_from_the_player_is_allowed() {
        let table = table();
        let world = world();
        let placement = can_place(&world, &table, [0.5, 0.0, 0.5], (2, 0, 0), STONE);
        assert!(placement.allowed, "got {:?}", placement.refusal);
    }

    #[test]
    fn a_block_above_the_head_is_allowed_because_the_body_stops_at_1_8() {
        let table = table();
        let world = world();
        let placement = can_place(&world, &table, [0.5, 0.0, 0.5], (0, 2, 0), STONE);
        assert!(
            placement.allowed,
            "y+2 is clear of a 1.8 body, got {:?}",
            placement.refusal
        );
    }

    #[test]
    fn an_unloaded_cell_is_never_placeable() {
        let table = table();
        let mut world = world();
        world.mark_unloaded(3, 0, 0);
        let placement = can_place(&world, &table, [0.5, 0.0, 0.5], (3, 0, 0), STONE);
        assert_eq!(placement.refusal, Some(Refusal::Unloaded));
    }

    #[test]
    fn placing_into_a_cell_that_already_has_collision_is_refused() {
        let table = table();
        let world = world();
        // (2, -1, 0) is the stone floor: solid, and not the state being placed.
        let placement = can_place(&world, &table, [0.5, 0.0, 0.5], (2, -1, 0), SLAB);
        assert_eq!(placement.refusal, Some(Refusal::AlreadyOccupied));
    }

    #[test]
    fn air_is_replaceable_and_re_placing_the_same_state_is_a_no_op() {
        let table = table();
        let world = world();
        assert!(
            can_place(&world, &table, [0.5, 0.0, 0.5], (2, 0, 0), STONE).allowed,
            "air is replaceable"
        );
        let same = can_place(&world, &table, [0.5, 0.0, 0.5], (2, -1, 0), STONE);
        assert!(
            same.allowed,
            "re-placing the existing state is a no-op, got {:?}",
            same.refusal
        );
    }

    #[test]
    fn a_slab_in_the_feet_cell_is_a_trap_because_it_grows_into_the_body() {
        // A player standing on a slab has feet at y + 0.5, so the feet cell is the
        // slab's own cell. Another slab there starts at the feet and rises into the
        // body, which vanilla refuses — the "same cell as the feet" shortcut would
        // have to answer this and a full block identically, and it cannot.
        let table = table();
        let mut world = world();
        world.set(0, 0, 0, SLAB);
        let placement = can_place(&world, &table, [0.5, 0.5, 0.5], (0, 0, 0), STONE);
        assert_eq!(placement.refusal, Some(Refusal::WouldTrapPlayer));
    }

    #[test]
    fn a_block_above_the_head_is_allowed_even_when_standing_on_a_slab() {
        // The body is 0.5..2.3 here, so cell y = 3 starts above it while y = 2 does
        // not. This is the placing counterpart of the support test: neither may use
        // cell indices as a stand-in for geometry.
        let table = table();
        let mut world = world();
        world.set(0, 0, 0, SLAB);
        assert_eq!(
            can_place(&world, &table, [0.5, 0.5, 0.5], (0, 2, 0), STONE).refusal,
            Some(Refusal::WouldTrapPlayer),
            "y = 2 is inside a body that ends at 2.3"
        );
        let placement = can_place(&world, &table, [0.5, 0.5, 0.5], (0, 3, 0), STONE);
        assert!(
            placement.allowed,
            "y = 3 is clear, got {:?}",
            placement.refusal
        );
    }

    #[test]
    fn breaking_the_block_under_the_feet_is_flagged_as_losing_the_floor() {
        let table = table();
        let world = world();
        let check = check_break(&world, &table, [0.5, 0.0, 0.5], (0, -1, 0));
        assert!(check.loaded && check.breakable);
        assert!(
            check.removes_floor,
            "that is the block holding the player up"
        );
        assert_eq!(check.hardness, Some(1.5), "stone is 1.5 s by hand");
    }

    #[test]
    fn breaking_a_neighbouring_block_does_not_touch_the_floor() {
        let table = table();
        let world = world();
        let check = check_break(&world, &table, [0.5, 0.0, 0.5], (1, -1, 0));
        assert!(!check.removes_floor);
    }

    #[test]
    fn breaking_a_supporting_slab_marks_the_floor_lost() {
        // The case index arithmetic gets wrong: the supporting slab is in the feet
        // cell, not the one below, because its top is at the feet height.
        let table = table();
        let mut world = world();
        world.set(0, 0, 0, SLAB);
        let check = check_break(&world, &table, [0.5, 0.5, 0.5], (0, 0, 0));
        assert!(
            check.removes_floor,
            "a slab the player stands on is the floor, wherever it is indexed"
        );
    }

    #[test]
    fn breaking_air_reports_nothing_to_break() {
        let table = table();
        let world = world();
        let check = check_break(&world, &table, [0.5, 0.0, 0.5], (1, 0, 0));
        assert!(check.loaded);
        assert!(!check.breakable, "air has no hardness to spend");
    }

    #[test]
    fn an_unloaded_break_target_is_reported_as_unloaded() {
        let table = table();
        let mut world = world();
        world.mark_unloaded(4, -1, 0);
        let check = check_break(&world, &table, [0.5, 0.0, 0.5], (4, -1, 0));
        assert!(!check.loaded);
        assert!(!check.breakable);
    }

    #[test]
    fn a_standing_player_on_flat_ground_is_still_valid() {
        let table = table();
        let world = world();
        assert_eq!(standing_still_valid(&world, &table, [0.5, 0.0, 0.5]), None);
    }

    #[test]
    fn a_player_standing_on_a_slab_is_still_supported() {
        // The stance check must use the same support rule as the break check,
        // otherwise a slab platform reads as "nothing under me" and every route
        // from it is refused.
        let table = table();
        let mut world = world();
        world.set(0, 0, 0, SLAB);
        assert_eq!(standing_still_valid(&world, &table, [0.5, 0.5, 0.5]), None);
    }

    #[test]
    fn mining_the_floor_out_from_under_the_player_is_detected() {
        let table = table();
        let mut world = world();
        world.set(0, -1, 0, AIR);
        assert_eq!(
            standing_still_valid(&world, &table, [0.5, 0.0, 0.5]),
            Some(Refusal::WouldDropPlayer)
        );
    }

    #[test]
    fn a_block_placed_into_the_head_cell_invalidates_the_stance() {
        let table = table();
        let mut world = world();
        world.set(0, 1, 0, STONE);
        assert_eq!(
            standing_still_valid(&world, &table, [0.5, 0.0, 0.5]),
            Some(Refusal::WouldTrapPlayer),
            "1.8 tall means the head cell matters"
        );
    }

    #[test]
    fn an_unloaded_floor_invalidates_the_stance_instead_of_assuming_solid() {
        let table = table();
        let mut world = world();
        world.mark_unloaded(0, -1, 0);
        assert_eq!(
            standing_still_valid(&world, &table, [0.5, 0.0, 0.5]),
            Some(Refusal::Unloaded)
        );
    }

    #[test]
    fn state_hits_is_false_for_air_and_true_for_a_full_block() {
        let table = table();
        let body = player_box([0.5, 0.0, 0.5]);
        assert!(!state_hits(&table, AIR, (0, 0, 0), body));
        assert!(state_hits(&table, STONE, (0, 0, 0), body));
        assert!(
            !state_hits(&table, STONE, (4, 0, 0), body),
            "a block four cells away does not intersect"
        );
    }

    #[test]
    fn a_tall_collider_in_the_cell_below_reaches_into_the_players_cell() {
        // A fence is 1.5 tall and belongs to its own cell, so one under the feet
        // overlaps a body that starts at y. Scanning only the body's own cells would
        // miss it and call the stance valid when it is not.
        let table = table();
        let body = player_box([0.5, 0.0, 0.5]);
        assert!(
            state_hits(&table, FENCE, (0, -1, 0), body),
            "a fence under the player pokes into the feet cell"
        );
    }

    #[test]
    fn cell_supports_answers_by_surface_height_not_by_cell_index() {
        let table = table();
        // A full block at y = -1 supports feet at y = 0.
        assert!(cell_supports(&table, STONE, (0, -1, 0), [0.5, 0.0, 0.5]));
        // The same block does not support feet at y = 1.
        assert!(!cell_supports(&table, STONE, (0, -1, 0), [0.5, 1.0, 0.5]));
        // A bottom slab at y = 0 supports feet at y = 0.5 ...
        assert!(cell_supports(&table, SLAB, (0, 0, 0), [0.5, 0.5, 0.5]));
        // ... and a top slab at y = 0 does not: its top is at y = 1.
        assert!(!cell_supports(&table, 11_162, (0, 0, 0), [0.5, 0.5, 0.5]));
        // A block two cells away does not support the feet, whatever its height.
        assert!(!cell_supports(&table, STONE, (2, -1, 0), [0.5, 0.0, 0.5]));
    }
}
