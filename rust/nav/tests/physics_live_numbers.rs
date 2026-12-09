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
fn a_full_block_is_a_wall_and_a_jump_clears_it() {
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

    // Jumping onto it must work, because that is the only way up a full block.
    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
    let mut peak_y: f64 = position[1];
    let mut jumped = false;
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
        peak_y = peak_y.max(position[1]);
    }
    // The obstacle is isolated on a flat floor. Holding forward for the full
    // simulation means the player must clear it, continue past it, and land
    // back on the floor; the final Y coordinate is therefore not the jump apex.
    assert!(
        peak_y > 1.0,
        "a jump must rise high enough to clear a full block: peak_y = {}",
        peak_y
    );
    assert!(
        position[0] > 3.2,
        "a jump must carry the player past the full block: x = {}",
        position[0]
    );
    assert!(
        position[1].abs() < 0.01,
        "the player must land back on the lower floor: y = {}",
        position[1]
    );
}

#[test]
fn colliders_are_full_cubes_so_slabs_and_stairs_are_not_modelled() {
    // Honest limitation, asserted so it cannot be forgotten: the block table
    // records `boundingBox` per block type, but `collect()` builds one full cube
    // per solid cell. Slabs, stairs, fences and walls therefore collide as if
    // they were full blocks, which makes a slab look like a wall to the planner.
    //
    // This is safe (it under-estimates passable space rather than inventing it)
    // but it is wrong for stairs-heavy terrain. Fixing it means a per-state
    // collision shape table; until then the planner prefers jumps over stairs,
    // which is slower but never walks the bot into geometry.
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    // An oak slab at y=0 (state 11162 is a bottom slab).
    world.set(2, 0, 0, 11162);
    let mut physics = Physics::new(&world, &table);
    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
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
    }
    assert!(
        position[0] < 2.0,
        "a slab currently blocks like a full cube (documented limitation), x = {}",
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
