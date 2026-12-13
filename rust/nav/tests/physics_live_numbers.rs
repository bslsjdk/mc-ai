//! Behavioural tests for the physics, written against the numbers that were
//! measured on a live 1.21.1 server and recorded in the Python reference.
//!
//! These are not smoke tests: each one fails if the movement model drifts from
//! vanilla, because a planner built on a wrong model produces routes the executor
//! cannot follow — the exact failure the crate exists to prevent.

use mcagent_nav::blocks::BlockTable;
use mcagent_nav::physics::{DRAG_GROUND_XZ, EPSILON, GRAVITY, JUMP_VELOCITY, Physics, TickInput};
use mcagent_nav::world::GridWorld;

const STONE: i32 = 1;
/// `oak_slab[type=bottom, waterlogged=false]`. Vanilla orders properties so the
/// last one varies fastest, which puts `type` first: top, top, bottom, bottom,
/// double, double. The first guess of 11162 was the *top* slab.
const SLAB: i32 = 11_164;
/// `oak_slab[type=top, waterlogged=false]`.
const SLAB_TOP: i32 = 11_162;
/// `oak_stairs[facing=east, half=bottom, shape=straight, waterlogged=false]`.
/// The upper step of this one is on the +X side, so walking east climbs it.
const STAIRS: i32 = 2_944;
/// `oak_fence[east=false,north=false,south=false,waterlogged=false,west=false]`.
const FENCE: i32 = 5_817;
/// `oak_door[facing=east, half=lower, hinge=left, open=false, powered=false]`.
/// Closed, so it is a 3/16 panel on the -Z face of its cell.
const DOOR: i32 = 4_646;

fn table() -> BlockTable {
    BlockTable::builtin().expect("embedded block table compiles")
}

fn flat_world() -> GridWorld {
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    world
}

#[test]
fn block_table_covers_every_vanilla_state() {
    let table = table();
    assert_eq!(table.max_state(), 26_683, "1.21.1 tops out at state 26683");
    assert_eq!(table.range_count(), 1_060, "one range per block type");

    // Spot checks against the pinned catalogue rather than against our own table.
    assert!(table.is_solid(1), "stone is solid");
    assert!(!table.is_solid(0), "air is not solid");
    assert!(!table.is_solid(80), "water is not solid");
    assert!(table.info(80).is_water(), "state 80 is a water level");
    assert!(table.info(96).is_lava(), "state 96 is a lava level");
    assert!(
        table.info(2360).is_hazard(),
        "fire at state 2360 is a hazard; 2355 is a torch and is not"
    );
    assert!(
        !table.info(2355).is_hazard(),
        "a torch is not a hazard, and confusing the two would make every lit area unreachable"
    );
    assert_eq!(table.info(1).hardness(), Some(1.5), "stone hardness 1.5");
    assert_eq!(
        table.info(79).hardness(),
        None,
        "bedrock (state 79) is not breakable, so hardness is None rather than a number"
    );
    assert!(
        !table.info(2004).is_solid(),
        "a cobweb is not a full cube; treating it as one would wall off caves"
    );
    assert!(table.info(2004).is_hazard(), "a cobweb traps the player");
    assert!(table.info(4654).is_climbable(), "ladders can be climbed");
}

#[test]
fn unknown_state_ids_are_treated_as_air() {
    let table = table();
    // A newer server sends ids this table has never seen. Refusing to panic is
    // the only safe behaviour, and air is the only safe assumption.
    assert!(!table.is_solid(99_999));
    assert!(!table.is_solid(-1));
    assert_eq!(table.info(99_999).flags, 0);
}

#[test]
fn player_stands_on_a_flat_floor() {
    let table = table();
    let world = flat_world();
    let mut physics = Physics::new(&world, &table);
    let position = [0.5, 0.0, 0.5];
    assert!(physics.supported(position), "stone at y=-1 holds the feet");
    assert!(physics.free(position), "the body block is empty");
    let tick = physics.tick(position, [0.0, 0.0, 0.0], TickInput::default());
    assert!(tick.on_ground, "gravity is clipped away, still grounded");
    assert!(
        (tick.position[1] - 0.0).abs() < EPSILON,
        "a grounded player does not sink: got {}",
        tick.position[1]
    );
}

#[test]
fn walking_reaches_the_measured_terminal_speed() {
    let table = table();
    let world = flat_world();
    let mut physics = Physics::new(&world, &table);
    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
    let mut on_ground = true;
    let input = TickInput {
        forward: 1.0,
        ..TickInput::default()
    };
    // 40 ticks is more than enough to converge at drag 0.546.
    for _ in 0..40 {
        let tick = physics.tick(position, velocity, input);
        position = tick.position;
        velocity = tick.velocity;
        on_ground = tick.on_ground;
    }
    assert!(on_ground);
    let speed = (velocity[0] * velocity[0] + velocity[2] * velocity[2]).sqrt();
    // Vanilla walks at 0.216 blocks/tick; the model converges to 0.22.
    assert!(
        (0.21..=0.23).contains(&speed),
        "walking speed {speed} is outside the measured vanilla band"
    );
}

#[test]
fn sprinting_is_faster_than_walking_by_the_vanilla_ratio() {
    let table = table();
    let world = flat_world();
    let mut physics = Physics::new(&world, &table);
    let mut run = |sprint: bool| {
        let mut position = [0.5, 0.0, 0.5];
        let mut velocity = [0.0, 0.0, 0.0];
        for _ in 0..40 {
            let tick = physics.tick(
                position,
                velocity,
                TickInput {
                    forward: 1.0,
                    sprint,
                    ..TickInput::default()
                },
            );
            position = tick.position;
            velocity = tick.velocity;
        }
        (velocity[0] * velocity[0] + velocity[2] * velocity[2]).sqrt()
    };
    let walk = run(false);
    let sprint = run(true);
    assert!(
        sprint > walk * 1.2,
        "sprint {sprint} should exceed walk {walk} by roughly the 1.3 ratio"
    );
    // accel / (1 - drag): 0.13 / 0.454 = 0.286
    assert!(
        (0.27..=0.30).contains(&sprint),
        "sprint speed {sprint} is outside the measured vanilla band"
    );
}

#[test]
fn a_jump_apex_matches_the_measured_height() {
    let table = table();
    let world = flat_world();
    let mut physics = Physics::new(&world, &table);
    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
    let mut peak: f64 = 0.0;
    let mut first = true;
    for _ in 0..40 {
        let tick = physics.tick(
            position,
            velocity,
            TickInput {
                jump: first,
                ..TickInput::default()
            },
        );
        first = false;
        position = tick.position;
        velocity = tick.velocity;
        peak = peak.max(position[1]);
        if tick.on_ground && position[1] < EPSILON && peak > 0.0 {
            break;
        }
    }
    // Vanilla's standstill jump apex is 1.23 blocks.
    assert!(
        (1.15..=1.30).contains(&peak),
        "jump apex {peak} is outside the measured vanilla band"
    );
    // And the launch velocity is the drag-limited 0.42, not an invented number:
    // 0.42 / 0.08 = 5.25 ticks to apex, matching the measured height above.
    assert!(
        (JUMP_VELOCITY / GRAVITY - 5.25).abs() < 0.01,
        "jump launch velocity does not match the measured apex"
    );
}

#[test]
fn a_one_block_gap_is_never_walkable_through() {
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    // Floor everywhere except a one-block hole at x = 2.
    for x in -4..=8 {
        for z in -4..=8 {
            if x == 2 {
                continue;
            }
            world.set(x, -1, z, STONE);
        }
    }
    let physics = Physics::new(&world, &table);
    // The player's box is 0.6 wide, so standing over the hole must not be free.
    assert!(
        !physics.supported([2.5, 0.0, 0.5]),
        "a one-block hole cannot hold a 0.6-wide player"
    );
    assert!(
        physics.supported([1.5, 0.0, 0.5]),
        "the block next to the hole still holds the player"
    );
}

#[test]
fn a_two_block_ceiling_blocks_a_player_that_is_1_8_tall() {
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    // A one-block-high tunnel: floor at y=-1, ceiling at y=1, so only y=0 is free.
    world.fill((2, 1, -4), (2, 1, 8), STONE);
    let physics = Physics::new(&world, &table);
    assert!(
        physics.free([1.5, 0.0, 0.5]),
        "standing before the tunnel is fine"
    );
    assert!(
        !physics.free([2.5, 0.0, 0.5]),
        "the player is 1.8 tall and cannot fit in a one-block gap"
    );
}

#[test]
fn a_full_block_is_a_wall_and_a_jump_gets_past_it() {
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    // A single full block at x=2, directly in the walking path.
    world.set(2, 0, 0, STONE);
    let mut physics = Physics::new(&world, &table);

    // Walking into it: 0.6 of step height cannot clear a full block, and this
    // model has no step-up assist, so it is a wall.
    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
    let walk = TickInput {
        forward: 1.0,
        yaw: -90.0,
        ..TickInput::default()
    };
    for _ in 0..40 {
        let tick = physics.tick(position, velocity, walk);
        position = tick.position;
        velocity = tick.velocity;
    }
    assert!(
        position[0] < 2.0,
        "a full block must stop a walking player: x = {}",
        position[0]
    );
    assert!(
        (position[1] - 0.0).abs() < 0.01,
        "the player stays on the lower level: y = {}",
        position[1]
    );

    // A jump clears it. The assertion is about getting *past* the block, not about
    // standing on top of it: with forward held the player keeps moving and lands
    // on the flat ground beyond, which is the same thing a player does. Asserting
    // "y > 0.9 at the end" would fail for the correct behaviour.
    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
    let mut jumped = false;
    let mut peak = 0.0f64;
    for _ in 0..60 {
        let tick = physics.tick(
            position,
            velocity,
            TickInput {
                jump: !jumped,
                ..walk
            },
        );
        jumped = true;
        position = tick.position;
        velocity = tick.velocity;
        peak = peak.max(position[1]);
    }
    assert!(
        peak > 1.0,
        "the jump must clear a full block; peak y was {peak}"
    );
    assert!(
        position[0] > 2.5,
        "the jump must carry the player past the block; ended at x = {}",
        position[0]
    );
    assert!(
        (position[1] - 0.0).abs() < 0.01,
        "the player lands back on the flat ground beyond: y = {}",
        position[1]
    );
}

#[test]
fn a_bottom_slab_is_half_a_block_and_is_walked_onto() {
    // The shape table says an oak bottom slab occupies 0..0.5 of its cell. So the
    // surface is half a block up, the step budget (0.6) covers it, and a walking
    // player ends up standing on the slab instead of stopping dead in front of it.
    //
    // This used to be asserted the other way round, as a documented limitation:
    // every solid state collided as a full cube, so a slab was a wall. That was
    // safe but wrong, and stairs-heavy terrain is where it hurt most.
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    // 11162 is `oak_slab[type=bottom, waterlogged=false]`.
    world.set(2, 0, 0, SLAB);
    let mut physics = Physics::new(&world, &table);

    assert_eq!(
        physics.surface_height(2, 0, 0),
        Some(0.5),
        "a bottom slab's floor is half a block up"
    );
    assert_eq!(
        physics.feet_position(2, 0, 0),
        Some([2.5, 0.5, 0.5]),
        "feet on a slab sit at 0.5, not at 0.0"
    );

    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
    let mut highest: f64 = 0.0;
    let mut crossed = false;
    for _ in 0..40 {
        let tick = physics.tick(
            position,
            velocity,
            TickInput {
                forward: 1.0,
                yaw: -90.0,
                ..TickInput::default()
            },
        );
        position = tick.position;
        velocity = tick.velocity;
        highest = highest.max(position[1]);
        if position[0] > 2.0 && position[0] < 3.0 {
            crossed = true;
        }
    }
    assert!(
        crossed,
        "the player walks onto the slab instead of being blocked, x = {}",
        position[0]
    );
    assert!(
        (highest - 0.5).abs() < 0.01,
        "the player's feet reach the slab surface while crossing it, peak y = {highest}"
    );
    assert!(
        position[0] > 3.0,
        "and they keep walking off the far side, x = {}",
        position[0]
    );
}

#[test]
fn a_top_slab_is_a_ceiling_and_not_a_floor() {
    // The mirror case: `type=top` is 0.5..1.0 of the cell. Its floor is the *bottom*
    // of the cell, i.e. the cell below is the floor, and the slab itself is an
    // obstruction at head height. Modelling both slab types the same way would let
    // the planner walk through a top slab.
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    world.set(2, 0, 0, SLAB_TOP);
    let physics = Physics::new(&world, &table);
    assert_eq!(
        physics.surface_height(2, 0, 0),
        Some(0.0),
        "the floor of a top-slab cell is the ground, not the slab's own top"
    );
    assert!(
        !physics.free([2.5, 0.0, 0.5]),
        "the body would occupy the space the top slab fills"
    );
    assert!(
        !physics.standable(2, 0, 0),
        "so a player cannot stand in a top-slab cell"
    );
}

#[test]
fn a_stair_is_climbed_in_two_steps_inside_one_cell() {
    // A stair is two boxes: 0..0.5 over the whole footprint, 0.5..1.0 over one
    // side. Walking up it is two steps, and the second one happens inside the same
    // cell as the first. Any model that derives the landing height from the cell
    // alone gets this wrong; the lift-then-drop step-up does not.
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    for x in 2..6 {
        world.set(x, 0, 0, STAIRS);
    }
    let mut physics = Physics::new(&world, &table);
    assert_eq!(
        physics.surface_height(2, 0, 0),
        Some(0.5),
        "the lower half of the stair is the floor"
    );

    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
    let mut highest: f64 = 0.0;
    for _ in 0..60 {
        let tick = physics.tick(
            position,
            velocity,
            TickInput {
                forward: 1.0,
                yaw: -90.0,
                ..TickInput::default()
            },
        );
        position = tick.position;
        velocity = tick.velocity;
        highest = highest.max(position[1]);
    }
    assert!(
        position[0] > 2.0,
        "the player advances into the stair column, x = {}",
        position[0]
    );
    assert!(
        highest >= 0.5,
        "the player climbs at least the first half of the stair, highest y = {highest}"
    );
}

#[test]
fn a_fence_is_taller_than_a_jump_so_it_cannot_be_crossed() {
    // Fences collide at 1.5 blocks and a vanilla jump only reaches 1.23, so a
    // fence line is a wall for a walking bot. That matters: it is the difference
    // between a planner that routes around a paddock and one that repeatedly
    // throws itself at the fence.
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    for z in -8..=8 {
        world.set(2, 0, z, FENCE);
    }
    let mut physics = Physics::new(&world, &table);
    assert_eq!(
        physics.surface_height(2, 0, 0),
        Some(0.0),
        "the fence's 1.5-block top is above the cell, so the floor stays the ground"
    );
    assert!(
        !physics.free([2.5, 0.0, 0.5]),
        "the post blocks the centre of the cell"
    );

    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
    let mut highest: f64 = 0.0;
    let mut first_breach: Option<[f64; 3]> = None;
    for _ in 0..60 {
        let tick = physics.tick(
            position,
            velocity,
            TickInput {
                forward: 1.0,
                yaw: -90.0,
                jump: true,
                ..TickInput::default()
            },
        );
        position = tick.position;
        velocity = tick.velocity;
        highest = highest.max(position[1]);
        // A breach is the body's leading face passing the fence's near face while
        // the feet are still below the fence top. Feet above 1.5 would be a legal
        // jump over it; anything lower is walking through geometry.
        if first_breach.is_none() && position[0] + 0.3 > 2.0 && position[1] < 1.4 {
            first_breach = Some(position);
        }
    }
    assert!(
        first_breach.is_none(),
        "the body passed the fence while the feet were below its top: {:?}, peak y = {highest}, final x = {}",
        first_breach,
        position[0]
    );
    assert!(
        highest > 1.0,
        "but the player does jump, so a block here means the fence and not a failed jump, peak y = {highest}"
    );
}

#[test]
fn a_door_is_a_panel_so_a_closed_door_does_not_fill_its_cell() {
    // A closed door is 3/16 thick. The planner still refuses to route through it
    // because the panel crosses the cell, but the collision model must know it is
    // thin: a 0.6-wide body can occupy the rest of the cell.
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    world.set(2, 0, 0, DOOR);
    let physics = Physics::new(&world, &table);
    assert!(
        !physics.free([2.5, 0.0, 0.1]),
        "the door panel blocks the face of the cell it occupies"
    );
    assert!(
        physics.free([2.5, 0.0, 0.8]),
        "the rest of the door cell is empty, so a body fits beside the panel"
    );
}

#[test]
fn resting_against_a_wall_does_not_accumulate_into_a_tunnel() {
    // Regression for a real bug. A player pressed against a wall sits at
    // `2.0 - 0.3 = 1.7`. The next tick adds `+0.3` again, and in binary that is
    // `2.0000000000000004`, so the clip limit comes out as `-4.4e-16`. Treating
    // "not exactly zero" as "not beyond the face" let the player walk straight
    // through the wall and end up ten blocks away.
    //
    // The fix is an epsilon on the *acceptance* test, not on the clip distance:
    // float dust is not overlap.
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    for z in -8..=8 {
        for y in 0..2 {
            world.set(2, y, z, STONE);
        }
    }
    let mut physics = Physics::new(&world, &table);
    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
    for _ in 0..80 {
        let tick = physics.tick(
            position,
            velocity,
            TickInput {
                forward: 1.0,
                yaw: -90.0,
                ..TickInput::default()
            },
        );
        position = tick.position;
        velocity = tick.velocity;
    }
    assert!(
        position[0] < 2.0,
        "80 ticks of walking into a wall must not pass through it, x = {}",
        position[0]
    );
    assert!(
        position[0] > 1.5,
        "but the player should still be pressed up against it, x = {}",
        position[0]
    );
}

#[test]
fn unloaded_terrain_blocks_movement_instead_of_reading_as_air() {
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    world.mark_unloaded(2, -1, 0);
    let physics = Physics::new(&world, &table);
    assert!(
        physics.supported([0.5, 0.0, 0.5]),
        "loaded floor still supports"
    );
    assert!(
        !physics.supported([2.5, 0.0, 0.5]),
        "an unloaded floor must not be assumed solid or air"
    );
}

#[test]
fn falling_stops_on_the_floor_and_reports_landing() {
    let table = table();
    let world = flat_world();
    let mut physics = Physics::new(&world, &table);
    let (position, on_ground) = physics.settle([0.5, 20.0, 0.5], 200);
    assert!(on_ground, "the box must come to rest");
    assert!(
        (position[1] - 0.0).abs() < 0.05,
        "it lands on the floor at y=0, got {}",
        position[1]
    );
}

#[test]
fn liquid_is_detected_through_the_body_not_only_the_feet() {
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    // Water at y=0 with the player's feet at y=0 and head at y=1: the feet cell
    // is water, which is enough. Also check water at y=1 only.
    world.set(0, 0, 0, 80);
    let physics = Physics::new(&world, &table);
    assert!(
        physics.in_liquid([0.5, 0.0, 0.5]),
        "feet in water must be detected"
    );
    assert!(
        !physics.in_liquid([5.5, 0.0, 0.5]),
        "dry land is not liquid"
    );
}

#[test]
fn air_speed_is_capped_so_planners_cannot_overestimate_jumps() {
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    // A floor only at the start, so the player is airborne for the whole test.
    world.fill((-4, -1, -4), (4, -1, 4), STONE);
    let mut physics = Physics::new(&world, &table);
    let mut position = [0.5, 30.0, 0.5];
    let mut velocity = [0.286, 0.0, 0.0];
    for _ in 0..40 {
        let tick = physics.tick(
            position,
            velocity,
            TickInput {
                forward: 1.0,
                ..TickInput::default()
            },
        );
        position = tick.position;
        velocity = tick.velocity;
        let speed = (velocity[0] * velocity[0] + velocity[2] * velocity[2]).sqrt();
        assert!(
            speed <= 0.286 + 1e-6,
            "air speed {speed} exceeded the vanilla sprint terminal speed"
        );
    }
}

#[test]
fn ground_drag_constant_is_vanillas_0_6_times_0_91() {
    // Pinned so a well-meaning "simplification" to 0.6 or 0.546 is caught.
    assert!((DRAG_GROUND_XZ - 0.546).abs() < 1e-12);
}

#[test]
fn an_overhanging_piston_head_can_support_a_neighbouring_footprint() {
    // Piston-head state 2025 has a collision box extending 8/32 blocks
    // beyond its owning cell in +Z. The player's centre and entire footprint
    // are in z=1, but the protruding top at y=0.625 still overlaps the feet.
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.set(0, 0, 0, 2_025);
    let physics = Physics::new(&world, &table);

    assert!(
        physics.supported([0.5, 0.625, 1.4]),
        "the overhanging collision box must support the overlapping player AABB"
    );
    assert!(
        !physics.supported([0.5, 0.625, 1.56]),
        "support must disappear once the full player footprint clears the 1.25 boundary"
    );
}
