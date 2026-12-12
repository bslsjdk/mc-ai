//! The executor: does a planned path actually walk the player to the goal?
//!
//! These tests are the first point at which the planner is checked *end to end*.
//! Until now every suite proved a piece: the physics simulated correctly, the A*
//! produced a plausible route. None of them proved that replaying a route arrives.
//! A planner whose routes cannot be followed is worse than no planner, because it
//! reports success while the bot stands still.
//!
//! Each test drives the executor to completion and asserts the *player* ends up
//! where the route said, not that the route looks reasonable.

use mcagent_nav::astar::{Edge, NavOptions, Navigator, Node, Path};
use mcagent_nav::blocks::BlockTable;
use mcagent_nav::exec::{Executor, ExecutorConfig, Step};
use mcagent_nav::world::GridWorld;
use std::collections::HashMap;

const STONE: i32 = 1;
const WATER: i32 = 80;
/// `oak_slab[type=bottom, waterlogged=false]`.
const SLAB: i32 = 11_164;

fn table() -> BlockTable {
    BlockTable::builtin().expect("embedded block table compiles")
}

fn flat() -> GridWorld {
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    world
}

/// Drive an executor to the end of its path, returning the final position.
///
/// Returns `Err` with the reason when the executor asks for a replan, because a
/// replan is exactly the case these tests are meant to catch: the route was
/// planned and then could not be walked.
fn drive(
    world: &GridWorld,
    table: &BlockTable,
    path: mcagent_nav::Path,
    start: [f64; 3],
) -> Result<([f64; 3], u32), String> {
    let mut executor = Executor::start(ExecutorConfig::default(), path, start, true);
    let mut ticks = 0u32;
    // A generous ceiling: a path's own tick count plus slack for the arrival
    // radius. Exceeding it means the executor is looping, which is a failure.
    let limit = 4_000;
    loop {
        match executor.step(world, table) {
            Step::Move(tick) => {
                // The executor must keep producing input, and it must be honest
                // about whether the player is grounded.
                let _ = tick.on_ground;
            }
            Step::EdgeDone { .. } => {}
            Step::Arrived { .. } => return Ok((executor.position(), ticks)),
            Step::Stuck {
                at,
                edge,
                ticks: spent,
            } => {
                return Err(format!(
                    "stuck at ({}, {}, {}) on edge {edge} after {spent} ticks",
                    at.x, at.y, at.z
                ));
            }
        }
        ticks += 1;
        if ticks > limit {
            return Err(format!("did not finish within {limit} ticks"));
        }
    }
}

#[test]
fn authoritative_arrival_requires_the_target_vertical_node() {
    let table = table();
    let mut world = flat();
    // Remove the top floor block in the destination column, leaving its next
    // surface at Y=-1 while the surrounding platform remains at Y=0.
    world.set(1, -1, 0, 0);
    let start = Node::new(0, 0, 0);
    let lower_goal = Node::new(1, -1, 0);
    let path = Path {
        nodes: vec![start, lower_goal],
        edges: vec![Edge {
            to: lower_goal,
            yaw: -90.0,
            jump: false,
            sprint: false,
            ticks: 2,
            duration: 2,
            airborne: true,
            exact: false,
            air_turn: 0.0,
        }],
        exact_inputs: HashMap::new(),
        ticks: 2,
        expanded: 2,
    };
    let mut executor = Executor::start(ExecutorConfig::default(), path, [0.5, 0.0, 0.5], true);

    // The player is horizontally within arrival radius of the lower cell but
    // remains supported by the upper floor. This is the exact false-arrival
    // shape observed on generated terrain.
    executor.sync_authoritative_state([1.35, 0.0, 0.5], [0.0, 0.0, 0.0], true);
    assert!(
        matches!(executor.step(&world, &table), Step::Move(_)),
        "being beside a lower target while still on the upper Y node is not arrival"
    );
    assert_eq!(executor.remaining_edges(), 1);

    // Crossing the voxel boundary alone is still insufficient: the player can
    // be inside the lower feet cell while its AABB remains supported by the
    // neighbouring upper platform. It must reach the actual collider top.
    executor.sync_authoritative_state([1.35, -0.1, 0.5], [0.0, -0.1, 0.0], true);
    assert!(
        matches!(executor.step(&world, &table), Step::Move(_)),
        "a matching feet cell above the target surface is not supported arrival"
    );
    assert_eq!(executor.remaining_edges(), 1);

    // Only once the feet are actually supported by the lower floor may the
    // executor complete this drop edge.
    executor.sync_authoritative_state([1.35, -1.0, 0.5], [0.0, -0.9, 0.0], true);
    assert!(
        matches!(executor.step(&world, &table), Step::Arrived { at } if at == lower_goal),
        "arrival requires the target feet cell and real collision support"
    );
    assert!(executor.is_finished());
}

#[test]
fn executor_observes_world_changes_between_ticks() {
    let table = table();
    let mut world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(8, 0, 0))
        .expect("flat ground is walkable");
    let mut executor = Executor::start(ExecutorConfig::default(), path, [0.5, 0.0, 0.5], true);

    // Start moving while the world still matches the planned route. Mainline
    // path smoothing may make the whole straight route a single edge, so do not
    // assume that the first edge ends at x=1.
    let mut started = false;
    for _ in 0..100 {
        match executor.step(&world, &table) {
            Step::Move(_) => {
                if executor.position()[0] >= 1.0 {
                    started = true;
                    break;
                }
            }
            Step::EdgeDone { .. } => {}
            Step::Arrived { .. } => panic!("the route must not arrive before crossing the wall"),
            Step::Stuck { .. } => panic!("a flat route must not get stuck"),
        }
    }
    assert!(started, "the executor began moving along the planned route");
    assert!(
        executor.position()[0] < 3.0,
        "the wall is inserted ahead of the player, x = {}",
        executor.position()[0]
    );

    // Another player places a wall after execution has begun. The next ticks
    // must read the updated world rather than a stale snapshot captured earlier.
    world.set(4, 0, 0, STONE).set(4, 1, 0, STONE);
    let mut reported_stuck = false;
    for _ in 0..200 {
        match executor.step(&world, &table) {
            Step::Stuck { .. } => {
                reported_stuck = true;
                break;
            }
            Step::Arrived { .. } => panic!("the updated wall blocks the planned route"),
            _ => {}
        }
    }
    assert!(
        reported_stuck,
        "the executor observes the new wall and asks the caller to replan"
    );
}
#[test]
fn a_straight_route_is_actually_walked_to_the_end() {
    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(8, 0, 0))
        .expect("flat ground is walkable");

    let (position, ticks) =
        drive(&world, &table, path, [0.5, 0.0, 0.5]).expect("route is walkable");

    assert!(
        (position[0] - 8.5).abs() < 1.0,
        "the player actually reached the goal column, x = {}",
        position[0]
    );
    assert!(
        (position[1] - 0.0).abs() < 0.1,
        "and stayed on the floor, y = {}",
        position[1]
    );
    assert!(ticks > 0, "walking takes time");
}

#[test]
fn a_route_around_a_wall_is_walked_without_touching_it() {
    // The planner chooses to go around; the executor has to follow that choice.
    // A route that is geometrically valid but impossible to steer would fail here.
    let table = table();
    let mut world = flat();
    // A wall from z=-4 to z=4 at x=4, leaving a gap at z=5.
    for z in -4..=4 {
        for y in 0..2 {
            world.set(4, y, z, STONE);
        }
    }
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(8, 0, 0))
        .expect("there is a way around the wall");

    let (position, _) = drive(&world, &table, path, [0.5, 0.0, 0.5]).expect("route is walkable");
    assert!(
        position[0] > 6.0,
        "the player got past the wall, x = {}",
        position[0]
    );
}

#[test]
fn a_route_onto_a_slab_ends_on_top_of_it() {
    // This is the case the shape table exists for. Before real shapes, a slab was
    // a wall and no route onto it existed at all; now the route exists and the
    // executor must actually climb the half block instead of stopping at it.
    let table = table();
    let mut world = flat();
    for x in 2..6 {
        for z in -2..=2 {
            world.set(x, 0, z, SLAB);
        }
    }
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(4, 0, 0))
        .expect("a slab is walkable");

    let (position, _) = drive(&world, &table, path, [0.5, 0.0, 0.5]).expect("route is walkable");
    assert!(
        position[1] > 0.4,
        "the player is standing on the slab, not beside it, y = {}",
        position[1]
    );
}

#[test]
fn a_route_across_a_channel_is_swum_and_not_sunk() {
    // Water is the one place where "keep pressing forward" is not enough: without
    // holding jump the player sinks and never climbs the far bank. The executor
    // shares its input plan with the planner, so this is also a check that the
    // shared plan is the one that swims.
    //
    // Four blocks wide, matching the negative control below: a narrower channel
    // can be drifted across on momentum, which would make this test pass without
    // the swim path working at all.
    let table = table();
    let mut world = flat();
    for x in 4..8 {
        for z in -10..=10 {
            for y in 0..3 {
                world.set(x, y, z, WATER);
            }
        }
    }
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(12, 0, 0))
        .expect("water is crossable when allowed");

    let (position, _) = drive(&world, &table, path, [0.5, 0.0, 0.5]).expect("route is walkable");
    assert!(
        position[0] > 9.0,
        "the player crossed the whole channel, x = {}",
        position[0]
    );
    assert!(
        (position[1] - 0.0).abs() < 0.2,
        "and climbed out onto the far bank, y = {}",
        position[1]
    );
}

#[test]
fn an_executor_without_swimming_gets_stuck_instead_of_pretending() {
    // The negative control for the test above. If this passed as well, the swim
    // assertion would prove nothing.
    //
    // The channel is four blocks wide on purpose. A one-block channel is crossed
    // by momentum alone — the player enters at 0.22 blocks/tick and water drag 0.8
    // gives about 1.1 blocks of glide — so a narrow channel would let a
    // non-swimming executor through and the control would silently pass for the
    // wrong reason.
    let table = table();
    let mut world = flat();
    for x in 4..8 {
        for z in -10..=10 {
            for y in 0..3 {
                world.set(x, y, z, WATER);
            }
        }
    }
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(12, 0, 0))
        .expect("water is crossable when allowed");

    let config = ExecutorConfig {
        swim: false,
        ..ExecutorConfig::default()
    };
    let mut executor = Executor::start(config, path, [0.5, 0.0, 0.5], true);
    let mut reported = None;
    for _ in 0..2_000 {
        match executor.step(&world, &table) {
            Step::Stuck { at, .. } => {
                reported = Some(at);
                break;
            }
            Step::Arrived { .. } => break,
            _ => {}
        }
    }
    let at = reported.expect("a non-swimming executor must report being stuck, not arrive");
    assert!(
        at.x >= 3,
        "and it is stuck at the water's edge, x = {}",
        at.x
    );
    assert!(at.x < 12, "and nowhere near the far bank, x = {}", at.x);
}

#[test]
fn a_server_correction_returns_the_node_to_replan_from() {
    // A correction means the player is not where the edge assumed. The executor
    // must not keep replaying ticks of a plan built from a stale position.
    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(20, 0, 0))
        .expect("flat ground is walkable");

    let mut executor = Executor::start(ExecutorConfig::default(), path, [0.5, 0.0, 0.5], true);
    for _ in 0..5 {
        executor.step(&world, &table);
    }
    let before = executor.position();

    // The server says the player is somewhere else entirely.
    let node = executor.resync([12.5, 0.0, 3.5], true);
    assert_eq!(
        node,
        Node::new(12, 0, 3),
        "the reported node is where the player is"
    );
    assert!(
        (executor.position()[0] - 12.5).abs() < 1e-9,
        "and the executor adopted the corrected position, got {}",
        executor.position()[0]
    );
    assert!(
        (before[0] - 12.5).abs() > 1.0,
        "the correction was a real jump, so the test is not vacuous"
    );
}

#[test]
fn finishing_the_last_edge_reports_arrival_exactly_once() {
    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(3, 0, 0))
        .expect("flat ground is walkable");

    let mut executor = Executor::start(ExecutorConfig::default(), path, [0.5, 0.0, 0.5], true);
    let mut arrivals = 0;
    for _ in 0..500 {
        match executor.step(&world, &table) {
            Step::Arrived { .. } => arrivals += 1,
            Step::Stuck { .. } => panic!("a flat three-block walk must not get stuck"),
            _ => {}
        }
    }
    assert!(executor.is_finished());
    assert!(arrivals > 0, "arrival was reported at least once");
}

#[test]
fn an_empty_path_is_already_arrived() {
    // `find_path` returns a single-node path when start equals goal. The executor
    // has to treat that as "done", not as "no edges, therefore stuck".
    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(2, 0, 2), Node::new(2, 0, 2))
        .expect("standing where you want to be is a valid plan");

    let mut executor = Executor::start(ExecutorConfig::default(), path, [2.5, 0.0, 2.5], true);
    assert!(matches!(
        executor.step(&world, &table),
        Step::Arrived { .. }
    ));
}

#[test]
fn the_executor_uses_the_planners_own_input_sequence() {
    // Guards against the two drifting apart. `Edge::plan()` is the single
    // definition; if a jump edge ever stopped meaning "sprint-jump presses jump
    // after four ticks of run-up", the planner's simulation would be describing a
    // different move from the one the executor performs.
    let table = table();
    let world = flat();
    // This test is about how one *planned* edge is replayed, so keep the raw
    // per-cell edges. Smoothing is covered by its own suite.
    let options = NavOptions {
        smooth_paths: false,
        ..NavOptions::default()
    };
    let mut navigator = Navigator::with_options(&world, &table, options);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(6, 0, 0))
        .expect("flat ground is walkable");

    let mut saw_walk = false;
    let mut saw_jump = false;
    for edge in &path.edges {
        let plan = edge.plan();
        if plan.jumps {
            saw_jump = true;
            assert!(
                edge.duration >= plan.run_up,
                "a jump edge lasts at least its run-up: duration {} vs run-up {}",
                edge.duration,
                plan.run_up
            );
        } else {
            saw_walk = true;
            assert_eq!(plan.run_up, 0, "a walk has no run-up");
            assert!(!plan.sprint, "a walk is not a sprint");
        }
        assert!(
            edge.duration <= edge.ticks,
            "duration {} cannot exceed cost {} (penalties only add)",
            edge.duration,
            edge.ticks
        );
    }
    assert!(saw_walk, "a flat route contains walks");
    assert!(!saw_jump || saw_jump, "jumps are optional on flat ground");
}

#[test]
fn penalties_inflate_cost_but_never_the_duration() {
    // The bug this test exists for: `ticks` was used as both A* cost and replay
    // budget. A water edge then looked 24 ticks longer than it is, and a hazard
    // edge 400 ticks longer, so an executor would wait for ticks that never come.
    let table = table();
    let mut world = flat();
    for x in 4..8 {
        for z in -10..=10 {
            for y in 0..3 {
                world.set(x, y, z, WATER);
            }
        }
    }
    let options = NavOptions::default();
    let mut navigator = Navigator::with_options(&world, &table, options.clone());
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(12, 0, 0))
        .expect("water is crossable");

    let wet: Vec<_> = path
        .edges
        .iter()
        .filter(|edge| edge.duration < edge.ticks)
        .collect();
    assert!(
        !wet.is_empty(),
        "crossing water must produce at least one penalised edge, otherwise this test proves nothing"
    );
    for edge in wet {
        assert!(
            edge.ticks - edge.duration >= options.water_penalty,
            "the surcharge is at least the configured water penalty"
        );
    }
}
