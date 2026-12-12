//! Parkour: the planner and the executor must agree on *jumps*, not just walks.
//!
//! Flat corridors only prove the bot can walk. Parkour is the harder question
//! the user actually cares about: can it clear a gap, climb a step, and land on
//! the far side — and does the physics it plans with match what the executor
//! replays?
//!
//! The first case is built from the real course geometry of
//! `testdata/parkour/parkour-1.21.1.zip`, read out of its chunk data:
//!
//!     start platform  (0,-42,0) (1,-42,0) (0,-42,1) (1,-42,1)  concrete
//!     first jump      (0,-42,3)                                 dark prismarine
//!
//! i.e. a 2x2 pad, one air column, then the next pad. Everything is relative to
//! a local origin here; the live probe records the same course in-world.

use mcagent_nav::astar::{Navigator, Node};
use mcagent_nav::blocks::BlockTable;
use mcagent_nav::exec::{Executor, Step};
use mcagent_nav::physics::Physics;
use mcagent_nav::world::GridWorld;

const STONE: i32 = 1;

fn table() -> BlockTable {
    BlockTable::builtin().expect("embedded block table compiles")
}

fn flat() -> GridWorld {
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    world
}

/// Plan a route and replay it through the executor against the same physics.
///
/// This is the only honest test of a jump: the planner's edge claims the player
/// lands somewhere, and the executor's physics has to reproduce it.
fn drive(world: &GridWorld, table: &BlockTable, start: Node, goal: Node) -> (Node, usize) {
    let mut navigator = Navigator::new(world, table);
    let path = navigator
        .find_path(start, goal)
        .unwrap_or_else(|error| panic!("no route {start:?} -> {goal:?}: {error}"));

    let start_position = [
        f64::from(start.x) + 0.5,
        f64::from(start.y),
        f64::from(start.z) + 0.5,
    ];
    let mut executor = Executor::start(Default::default(), path, start_position, true);
    let mut position = start_position;
    let mut velocity = [0.0, 0.0, 0.0];
    let mut on_ground = true;
    let mut ticks = 0usize;

    loop {
        ticks += 1;
        assert!(ticks < 2_000, "route never finished in 2000 ticks");
        match executor.step(world, table) {
            Step::Move(tick) => {
                let simulated = Physics::new(world, table).tick(position, velocity, tick.input);
                position = simulated.position;
                velocity = simulated.velocity;
                on_ground = simulated.on_ground;
                executor.sync_authoritative_state(position, velocity, on_ground);
            }
            Step::EdgeDone { .. } => {
                executor.sync_authoritative_state(position, velocity, on_ground);
            }
            Step::Arrived { at } => return (at, ticks),
            Step::Stuck {
                at,
                edge,
                ticks: stuck,
            } => {
                panic!("parkour edge {edge} got stuck at {at:?} after {stuck} ticks");
            }
        }
    }
}

#[test]
fn clears_a_one_block_gap() {
    // The real map's first jump: a 2x2 pad, one air column, then the next pad.
    let table = table();
    let mut world = flat();
    for z in -64..=64 {
        world.set(2, -1, z, 0);
    }
    let (at, ticks) = drive(&world, &table, Node::new(0, 0, 0), Node::new(4, 0, 0));
    assert_eq!(at, Node::new(4, 0, 0), "did not land on the far side");
    println!("one-block gap cleared in {ticks} ticks");
}

#[test]
fn the_first_jump_of_the_real_course_is_a_jump_edge() {
    // Rebuild the course's first jump shape: pad at x=0,1, air at x=2, pad at x=3.
    // The route must contain a jump edge, not a walk.
    let table = table();
    let mut world = flat();
    for z in -64..=64 {
        world.set(2, -1, z, 0);
    }
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(3, 0, 0))
        .expect("the first course jump must be pathable");
    assert!(
        path.edges.iter().any(|edge| edge.jump),
        "crossing an air column requires a jump edge: {:?}",
        path.edges
    );
    println!(
        "first-jump route uses {} edges, jump={}",
        path.edges.len(),
        path.edges.iter().filter(|e| e.jump).count()
    );
}

#[test]
fn clears_a_two_block_gap_with_a_run_up() {
    // Two air columns: a standing jump cannot do this, so the route needs a
    // run-up jump. The physics must reproduce the landing.
    let table = table();
    let mut world = flat();
    for z in -64..=64 {
        for x in [3, 4] {
            world.set(x, -1, z, 0);
        }
    }
    let (at, ticks) = drive(&world, &table, Node::new(0, 0, 0), Node::new(8, 0, 0));
    assert_eq!(
        at,
        Node::new(8, 0, 0),
        "did not land after the two-block gap"
    );
    println!("two-block gap cleared in {ticks} ticks");
}

#[test]
fn climbs_a_one_block_step() {
    let table = table();
    let mut world = flat();
    for z in -64..=64 {
        for x in 4..=8 {
            world.set(x, 0, z, STONE);
        }
    }
    let (at, ticks) = drive(&world, &table, Node::new(0, 0, 0), Node::new(6, 1, 0));
    assert_eq!(at.y, 1, "did not end on top of the step: {at:?}");
    println!("one-block step climbed in {ticks} ticks");
}

#[test]
fn refuses_a_three_block_wall() {
    // A three-block wall is not climbable by a single jump. The planner must say
    // so rather than inventing a route the executor cannot follow.
    let table = table();
    let mut world = flat();
    for z in -64..=64 {
        for y in 0..3 {
            world.set(4, y, z, STONE);
        }
    }
    let mut navigator = Navigator::new(&world, &table);
    let result = navigator.find_path(Node::new(0, 0, 0), Node::new(8, 0, 0));
    assert!(
        result.is_err(),
        "a three-block wall across the whole world must be unpathable, got {:?}",
        result.map(|path| path.edges.len())
    );
    println!("three-block wall correctly refused");
}
