//! Focused diagnostics for water edges.
//!
//! The full navigation suite can only say "no path"; these tests drive the
//! physics directly through a channel so a failure names the exact tick and
//! position where the model and the expectation disagree.

use mcagent_nav::blocks::BlockTable;
use mcagent_nav::physics::{Physics, TickInput};
use mcagent_nav::world::{BlockView, GridWorld};

const STONE: i32 = 1;
const WATER: i32 = 80;

fn table() -> BlockTable {
    BlockTable::builtin().expect("embedded block table compiles")
}

/// A channel at x = 4..=5: stone banks at y=-1, water from y=-1 up, floor at y=-2.
fn channel() -> GridWorld {
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    for z in -8..=8 {
        for x in 4..=5 {
            world.set(x, -1, z, WATER);
            world.set(x, 0, z, WATER);
            world.set(x, -2, z, STONE);
        }
    }
    world
}

#[test]
fn walking_into_a_channel_actually_enters_the_water() {
    let table = table();
    let world = channel();
    let mut physics = Physics::new(&world, &table);

    // Start on the bank, walk east (+X) toward the channel.
    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
    // yaw -90 faces +X (facing is (-sin, cos), so sin = -1, cos = 0).
    let input = TickInput {
        forward: 1.0,
        yaw: -90.0,
        ..TickInput::default()
    };

    let mut entered_water = false;
    let mut min_y = position[1];
    for _ in 0..60 {
        let tick = physics.tick(position, velocity, input);
        position = tick.position;
        velocity = tick.velocity;
        min_y = min_y.min(position[1]);
        if tick.in_liquid {
            entered_water = true;
        }
        if position[0] > 6.5 {
            break;
        }
    }
    assert!(
        entered_water,
        "walking east from the bank must reach the water; ended at {position:?}"
    );
    assert!(
        min_y < 0.5,
        "the player must sink below the bank level; min y was {min_y}"
    );
}

#[test]
fn swimming_holds_jump_and_climbs_out_the_far_bank() {
    let table = table();
    let world = channel();
    let mut physics = Physics::new(&world, &table);

    // Start in the middle of the channel, in the water.
    let mut position = [4.5, 0.0, 0.5];
    let mut velocity = [0.0, 0.0, 0.0];
    let input = TickInput {
        forward: 1.0,
        yaw: -90.0,
        jump: true,
        ..TickInput::default()
    };

    let mut reached_far_bank = false;
    for tick_index in 0..200 {
        let tick = physics.tick(position, velocity, input);
        position = tick.position;
        velocity = tick.velocity;
        if position[0] >= 6.0 && position[1] >= 0.0 && !tick.in_liquid {
            reached_far_bank = true;
            eprintln!("left the water at tick {tick_index}: {position:?}");
            break;
        }
    }
    assert!(
        reached_far_bank,
        "holding jump while swimming east must climb the far bank; ended at {position:?}"
    );
}

#[test]
fn a_standing_position_inside_the_channel_is_the_water_surface() {
    let table = table();
    let world = channel();
    // The bank is a standing position at y=0 over stone at y=-1.
    assert!(table.is_solid(world.block_state(0, -1, 0).unwrap()));
    // Inside the channel, y=-1 is water, so the feet block is not solid and the
    // only legal standing height is y=0 (water is not solid, so it is free but
    // unsupported), which means the planner must not treat it as a node.
    assert!(table.info(world.block_state(4, -1, 0).unwrap()).is_water());
    assert!(!table.info(world.block_state(4, -1, 0).unwrap()).is_solid());
}
