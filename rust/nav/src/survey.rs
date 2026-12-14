//! Terrain observation for the caller that is doing the deciding.
//!
//! Navigation answers "how do I get there"; this module answers "what is around
//! me right now", which is the question the brain needs between movement ticks.
//! A bot that only looks when it is planning cannot react to a hole that opened
//! up two blocks ahead, or step around lava that a player just placed.
//!
//! The report is deliberately raw. It does not decide to jump, detour or bridge —
//! it hands the caller structured facts measured with the same physics the
//! planner uses, so the caller stays the brain and the client stays the hands:
//!
//! * a square ring of columns around the player, each with the height of the
//!   highest floor under it;
//! * the height delta to the player's own footing, so a one-block pit (jumpable)
//!   reads differently from a four-block drop (needs a bridge or a detour);
//! * what occupies each column at body height — water, lava, hazard, solid,
//!   air — so a caller can avoid walking into something that is not a wall.
//!
//! Everything fails closed. An unloaded column is reported as [`ColumnKind::Unknown`]
//! and has no floor; it is never guessed to be air, because "assume air and keep
//! running" is exactly how a bot walks off the edge of loaded terrain.

use crate::blocks::BlockTable;
use crate::physics::Physics;
use crate::world::BlockView;

/// How far above and below the feet to look for a floor, in blocks.
///
/// Two up covers a step the player can walk up onto; six down distinguishes a
/// jumpable one-block hole from a drop deep enough to be lethal or need a bridge.
pub const SURVEY_ABOVE: i32 = 2;
pub const SURVEY_BELOW: i32 = 6;

/// What a column contains at the player's body height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnKind {
    /// The server has not sent this column: never treat it as empty ground.
    Unknown,
    /// Passable non-solid space with a floor below. The separate climbable field
    /// disambiguates ladders and vines from plain air.
    Air,
    /// Ordinary solid geometry.
    Solid,
    /// Water; passable but slow, and swimming may be required.
    Water,
    /// Lava; passable in physics but a caller should route around it.
    Lava,
    /// Cactus, fire, cobweb, powder snow or a portal: hurts or traps.
    Hazard,
}

/// One probed column around the player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Column {
    /// Offset from the player's feet cell on X.
    pub dx: i32,
    /// Offset from the player's feet cell on Z.
    pub dz: i32,
    /// Absolute block X.
    pub x: i32,
    /// Absolute block Z.
    pub z: i32,
    /// What occupies this column at body height.
    pub kind: ColumnKind,
    /// Whether the body-height block can be climbed without jumping.
    ///
    /// This is independent of kind: ladders can have a collision shape while
    /// vines are passable, but both must retain their climbable semantics.
    pub climbable: bool,
    /// Absolute height of the highest floor found under this column.
    ///
    /// `None` means either unloaded terrain or no floor in the search window —
    /// both are "do not step here blindly", and the caller has `kind` to tell
    /// them apart.
    pub surface: Option<f64>,
    /// Classification of the candidate landing cell at the measured surface.
    ///
    /// This is distinct from kind, which describes the player's current
    /// body-height cell and can differ when surveying a ledge or liquid surface.
    pub surface_kind: Option<ColumnKind>,
    /// Whether the reported surface is a safe place for the full player body.
    ///
    /// Checks footprint support, body/head clearance, hazards and loaded terrain.
    pub standable: bool,
    /// How much lower this column's floor is than the player's own footing.
    ///
    /// Positive means a drop (a pit or ledge a jump/bridge has to cross);
    /// negative means a step up. `None` when either floor is unknown.
    pub drop: Option<f64>,
}

impl Column {
    /// True when the caller can put a standing player here on the reported floor.
    ///
    /// This is a hint, not a promise: [`crate::physics::Physics::standable`] also
    /// checks head clearance, which a column survey does not model.
    pub fn has_floor(&self) -> bool {
        self.surface.is_some()
    }

    /// True when this column is a hole relative to the player's footing.
    pub fn is_pit(&self) -> bool {
        self.drop.is_some_and(|drop| drop >= 0.9)
    }

    /// True when this column is a step the player would have to climb.
    pub fn is_step_up(&self) -> bool {
        self.drop.is_some_and(|drop| drop <= -0.9)
    }
}

/// The player's own footing, measured with the same surface rule as the survey.
fn player_surface<V: BlockView + ?Sized>(
    physics: &Physics<'_, V>,
    position: [f64; 3],
) -> Option<f64> {
    let x = position[0].floor() as i32;
    let z = position[2].floor() as i32;
    let feet_y = position[1].floor() as i32;
    (feet_y - SURVEY_BELOW..=feet_y + SURVEY_ABOVE)
        .rev()
        .find_map(|y| physics.surface_height(x, y, z))
}

/// Classify a column at the player's body height.
fn column_kind<V: BlockView + ?Sized>(
    view: &V,
    table: &BlockTable,
    x: i32,
    y: i32,
    z: i32,
) -> (ColumnKind, bool) {
    let Some(state) = view.block_state(x, y, z) else {
        return (ColumnKind::Unknown, false);
    };
    let info = table.info(state);
    let climbable = info.is_climbable();
    // Liquids before hazard: lava carries both LAVA and HAZARD flags, but the
    // caller needs to know it is lava (bucketable, avoidable) rather than a
    // generic hazard like a cobweb. Water is never a hazard, so order only
    // matters for lava.
    let kind = if info.is_lava() {
        ColumnKind::Lava
    } else if info.is_water() {
        ColumnKind::Water
    } else if info.is_hazard() {
        ColumnKind::Hazard
    } else if info.is_solid() {
        ColumnKind::Solid
    } else {
        ColumnKind::Air
    };
    (kind, climbable)
}

/// Find the highest floor under one column within the search window.
fn column_surface<V: BlockView + ?Sized>(
    physics: &Physics<'_, V>,
    x: i32,
    z: i32,
    feet_y: i32,
) -> Option<f64> {
    (feet_y - SURVEY_BELOW..=feet_y + SURVEY_ABOVE)
        .rev()
        .find_map(|y| physics.surface_height(x, y, z))
}

/// Survey the square ring of columns within `radius` of the player's feet.
///
/// The centre column is included, which gives the caller the player's own
/// footing and current body-cell kind in the same result. Unloaded columns are
/// included as [`ColumnKind::Unknown`] rather than dropped, so the caller can
/// tell "nothing there" from "not loaded yet".
pub fn survey<V: BlockView + ?Sized>(
    view: &V,
    table: &BlockTable,
    position: [f64; 3],
    radius: i32,
) -> Vec<Column> {
    let radius = radius.max(0);
    let physics = Physics::new(view, table);
    let x0 = position[0].floor() as i32;
    let z0 = position[2].floor() as i32;
    let feet_y = position[1].floor() as i32;
    let own = player_surface(&physics, position);

    let mut out = Vec::with_capacity(((2 * radius + 1) * (2 * radius + 1)) as usize);
    for dz in -radius..=radius {
        for dx in -radius..=radius {
            let x = x0 + dx;
            let z = z0 + dz;
            let surface = column_surface(&physics, x, z, feet_y);
            let surface_kind =
                surface.map(|height| column_kind(view, table, x, height.floor() as i32, z).0);
            let standable =
                surface.is_some_and(|height| physics.standable(x, height.floor() as i32, z));
            let drop = surface.zip(own).map(|(other, here)| here - other);
            let (kind, climbable) = column_kind(view, table, x, feet_y, z);
            out.push(Column {
                dx,
                dz,
                x,
                z,
                kind,
                climbable,
                surface,
                surface_kind,
                standable,
                drop,
            });
        }
    }
    out
}

/// Pits and ledges in a survey, deepest first.
///
/// The caller uses this to decide whether to jump, bridge or turn: a one-block
/// drop is a jump, a deep one is something else entirely.
pub fn pits(columns: &[Column]) -> Vec<Column> {
    let mut found: Vec<Column> = columns
        .iter()
        .copied()
        .filter(|column| column.is_pit())
        .collect();
    found.sort_by(|a, b| {
        b.drop
            .unwrap_or(f64::NEG_INFINITY)
            .total_cmp(&a.drop.unwrap_or(f64::NEG_INFINITY))
    });
    found
}

#[cfg(test)]
mod tests {
    use super::{ColumnKind, Physics, pits, survey};
    use crate::blocks::BlockTable;
    use crate::world::GridWorld;

    const STONE: i32 = 1;
    const AIR: i32 = 0;
    const WATER: i32 = 80;
    const LAVA: i32 = 96;
    /// Cobweb, tagged HAZARD in the pinned 1.21.1 table.
    const COBWEB: i32 = 2_004;
    /// A ladder state from the pinned 1.21.1 block-state registry.
    const LADDER: i32 = 4_654;
    /// A vine state from the pinned 1.21.1 block-state registry.
    const VINE: i32 = 6_837;

    fn table() -> BlockTable {
        BlockTable::builtin().expect("embedded block table compiles")
    }

    fn world() -> GridWorld {
        let mut world = GridWorld::new(-64, 384);
        world.flat(0, STONE);
        world
    }

    fn at(columns: &[super::Column], dx: i32, dz: i32) -> super::Column {
        columns
            .iter()
            .copied()
            .find(|column| column.dx == dx && column.dz == dz)
            .unwrap_or_else(|| panic!("no column at offset ({dx}, {dz})"))
    }

    #[test]
    fn flat_ground_has_no_pits_and_a_stone_column() {
        let table = table();
        let world = world();
        let columns = survey(&world, &table, [0.5, 0.0, 0.5], 1);
        assert_eq!(columns.len(), 9, "a 3x3 ring includes the centre");
        let centre = at(&columns, 0, 0);
        assert_eq!(centre.kind, ColumnKind::Air, "body-height cell is air");
        assert!((centre.surface.unwrap() - 0.0).abs() < 1.0e-6);
        assert_eq!(centre.surface_kind, Some(ColumnKind::Air));
        assert!(centre.standable, "flat ground is a valid standing position");
        assert!(pits(&columns).is_empty(), "flat ground has no holes");
    }

    #[test]
    fn a_missing_floor_column_reads_as_a_one_block_pit() {
        let table = table();
        let mut world = world();
        // Remove the floor at (1, 0) and dig one deeper so the surface drops.
        world.set(1, -1, 0, AIR);
        world.set(1, -2, 0, AIR);
        let columns = survey(&world, &table, [0.5, 0.0, 0.5], 1);
        let hole = at(&columns, 1, 0);
        assert!(
            hole.is_pit(),
            "the floor dropped a block, got drop {:?}",
            hole.drop
        );
        assert!(
            (hole.drop.unwrap() - 2.0).abs() < 1.0e-6,
            "from y=0 down to y=-2 is a two-block drop"
        );
        assert_eq!(pits(&columns)[0].dx, 1, "the pit is reported to the caller");
    }

    #[test]
    fn a_step_up_has_a_negative_drop_not_a_pit() {
        let table = table();
        let mut world = world();
        world.set(1, 0, 0, STONE);
        let columns = survey(&world, &table, [0.5, 0.0, 0.5], 1);
        let step = at(&columns, 1, 0);
        assert!(step.is_step_up(), "a raised column is a step, not a hole");
        assert!(!step.is_pit());
        assert!((step.drop.unwrap() + 1.0).abs() < 1.0e-6);
    }

    #[test]
    fn climbable_semantics_are_preserved_independently_of_collision_kind() {
        let table = table();
        let mut world = world();
        world.set(1, 0, 0, LADDER); // ladder, solid collision and CLIMB flag
        world.set(0, 0, 1, VINE); // vine, passable and CLIMB flag
        let columns = survey(&world, &table, [0.5, 0.0, 0.5], 1);
        let ladder = at(&columns, 1, 0);
        let vine = at(&columns, 0, 1);
        assert!(ladder.climbable, "ladder must preserve its climb flag");
        assert!(vine.climbable, "vine must preserve its climb flag");
        assert_eq!(ladder.kind, ColumnKind::Solid);
        assert_eq!(vine.kind, ColumnKind::Air);
    }

    #[test]
    fn water_and_lava_are_reported_by_kind_not_confused_with_air() {
        let table = table();
        let mut world = world();
        world.set(1, 0, 0, WATER);
        world.set(-1, 0, 0, LAVA);
        let columns = survey(&world, &table, [0.5, 0.0, 0.5], 1);
        assert_eq!(at(&columns, 1, 0).kind, ColumnKind::Water);
        assert_eq!(at(&columns, -1, 0).kind, ColumnKind::Lava);
    }

    #[test]
    fn surface_kind_describes_the_landing_cell_not_current_body_height() {
        let table = table();
        let mut world = world();
        world.set(1, 0, 0, WATER);
        // Observe from one block above the water: the body-height cell is air,
        // but the candidate landing cell at the floor height is water.
        let columns = survey(&world, &table, [0.5, 1.0, 0.5], 1);
        let water_column = at(&columns, 1, 0);
        assert_eq!(water_column.kind, ColumnKind::Air);
        assert_eq!(water_column.surface_kind, Some(ColumnKind::Water));
        assert!(
            water_column.standable,
            "clear water with known body space is occupiable"
        );
    }

    #[test]
    fn headroom_is_part_of_standability_not_just_floor_presence() {
        let table = table();
        let mut world = world();
        world.set(1, 1, 0, STONE);
        let columns = survey(&world, &table, [0.5, 0.0, 0.5], 1);
        let blocked = at(&columns, 1, 0);
        assert!(blocked.has_floor());
        assert_eq!(
            blocked.surface,
            Some(2.0),
            "the top of the overhang is itself a higher surface"
        );
        assert!(
            blocked.standable,
            "the reported surface is the top of the overhang, not the blocked ground cell"
        );
        assert!(
            !Physics::new(&world, &table).standable(1, 0, 0),
            "the original ground-level position has blocked body clearance"
        );
    }

    #[test]
    fn lava_is_never_reported_as_a_standable_landing() {
        let table = table();
        let mut world = world();
        world.set(1, 0, 0, LAVA);
        let columns = survey(&world, &table, [0.5, 0.0, 0.5], 1);
        let lava = at(&columns, 1, 0);
        assert_eq!(lava.surface_kind, Some(ColumnKind::Lava));
        assert!(!lava.standable, "lava is liquid but never a safe landing");
    }

    #[test]
    fn liquid_surface_is_not_standable_without_full_body_headroom() {
        let table = table();
        let mut world = world();
        world.set(1, 0, 0, WATER);
        world.set(1, 1, 0, STONE);
        // Survey reports the highest known surface, which is the top of the
        // low ceiling block in this column. Test the water cell itself through
        // the shared physics predicate rather than mislabeling that higher surface.
        let physics = Physics::new(&world, &table);
        assert!(
            !physics.standable(1, 0, 0),
            "water is not occupiable when the player's body intersects a low ceiling"
        );
    }

    #[test]
    fn a_hazard_in_the_body_cell_is_flagged() {
        let table = table();
        let mut world = world();
        // Body-height cell beside the player, floor still intact.
        world.set(1, 0, 0, COBWEB);
        let columns = survey(&world, &table, [0.5, 0.0, 0.5], 1);
        let hazard = at(&columns, 1, 0);
        assert_eq!(hazard.kind, ColumnKind::Hazard);
        assert!(!hazard.standable, "a body-height hazard is not a safe goal");
    }

    #[test]
    fn an_unloaded_column_is_unknown_and_has_no_floor() {
        let table = table();
        let mut world = world();
        world.mark_unloaded(1, 0, 0);
        world.mark_unloaded(1, -1, 0);
        world.mark_unloaded(1, -2, 0);
        world.mark_unloaded(1, -3, 0);
        world.mark_unloaded(1, -4, 0);
        world.mark_unloaded(1, -5, 0);
        world.mark_unloaded(1, -6, 0);
        world.mark_unloaded(1, 1, 0);
        world.mark_unloaded(1, 2, 0);
        let columns = survey(&world, &table, [0.5, 0.0, 0.5], 1);
        let unknown = at(&columns, 1, 0);
        assert_eq!(unknown.kind, ColumnKind::Unknown);
        assert_eq!(unknown.surface, None, "unknown terrain is not a floor");
        assert_eq!(unknown.surface_kind, None);
        assert!(!unknown.standable, "unloaded terrain is never a safe goal");
        assert_eq!(unknown.drop, None);
    }

    #[test]
    fn a_slab_floor_is_measured_at_its_real_height() {
        let table = table();
        let mut world = world();
        // Bottom slab at y=0 puts the surface at 0.5, not at cell index 0.
        world.set(0, 0, 0, 11_164);
        let columns = survey(&world, &table, [0.5, 0.5, 0.5], 0);
        let centre = at(&columns, 0, 0);
        assert!(
            (centre.surface.unwrap() - 0.5).abs() < 1.0e-6,
            "surface comes from the shape, got {:?}",
            centre.surface
        );
    }

    #[test]
    fn radius_zero_still_reports_the_players_own_column() {
        let table = table();
        let world = world();
        let columns = survey(&world, &table, [0.5, 0.0, 0.5], -5);
        assert_eq!(columns.len(), 1, "negative radius clamps to zero");
        assert_eq!(at(&columns, 0, 0).x, 0);
    }
}
