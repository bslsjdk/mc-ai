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

use mcagent_nav::astar::{Edge, MovementState, NavOptions, Navigator, Node, Path, SearchProgress};
use mcagent_nav::blocks::BlockTable;
use mcagent_nav::exec::{Executor, Step};
use mcagent_nav::physics::Physics;
use mcagent_nav::pilot::{Pilot, PilotConfig, PilotStep};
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
fn move_tick_carries_the_executor_state_for_a_rest_started_jump() {
    let table = table();
    let world = flat();
    let start = Node::new(0, 0, 0);
    let goal = Node::new(0, 0, 1);
    let edge = Edge {
        to: goal,
        yaw: 0.0,
        jump: true,
        sprint: false,
        ticks: 4,
        duration: 4,
        airborne: true,
        run_up: 0,
        forward_ticks: 0,
        brake_ticks: 0,
        exact: false,
        air_turn: 0.0,
    };
    let path = Path {
        nodes: vec![start, goal],
        edges: vec![edge],
        ..Path::default()
    };
    let position = [0.5, 0.0, 0.5];
    let mut executor = Executor::start(Default::default(), path, position, true);

    // The preceding walk can leave forward momentum. A named jump is planned
    // from rest, so the executor's resulting state must use that same condition.
    executor.sync_authoritative_state(position, [0.0, 0.0, 0.2], true);
    let Step::Move(tick) = executor.step(&world, &table) else {
        panic!("jump edge must produce its first movement tick");
    };

    assert!(
        (tick.velocity[2] - 0.1).abs() < 1.0e-6,
        "the jump's first tick must be simulated from horizontal rest: {:?}",
        tick.velocity
    );
    assert!(
        (tick.position[2] - (position[2] + tick.velocity[2])).abs() < 1.0e-6,
        "returned position and velocity must belong to the same physics step"
    );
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
fn a_chain_of_three_gaps_is_planned_and_replayed_in_one_route() {
    // Parkour's real question is not one jump but a chain: land, and the next
    // jump starts immediately from wherever the previous one settled. The
    // planner must produce a single route containing several jump edges, and
    // one executor replay must carry the live kinematics through every hop
    // without a replan between legs. This is the shape survival-mode terrain
    // crossing uses: one goal, one plan, continuous hops.
    let table = table();
    let mut world = flat();
    // A course of isolated pads with a one-column gap between each, along +z:
    // pads at z=0..1, 3..4, 6..7, 9..10; air at z=2, 5, 8.
    let pads: Vec<(i32, i32)> = vec![
        (0, 0),
        (1, 0),
        (0, 1),
        (1, 1),
        (0, 3),
        (1, 3),
        (0, 4),
        (1, 4),
        (0, 6),
        (1, 6),
        (0, 7),
        (1, 7),
        (0, 9),
        (1, 9),
        (0, 10),
        (1, 10),
    ];
    for x in -16..=16 {
        for z in -16..=16 {
            world.set(x, -1, z, 0);
        }
    }
    for (x, z) in pads {
        world.set(x, -1, z, STONE);
    }

    let start = Node::new(0, 0, 0);
    let goal = Node::new(0, 0, 9);

    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(start, goal)
        .expect("a chain of one-gap hops must be pathable in a single route");

    let jumps = path.edges.iter().filter(|edge| edge.jump).count();
    assert!(
        jumps >= 3,
        "crossing three gaps needs at least three jump edges, got {jumps}: {:?}",
        path.edges
    );
    assert_eq!(path.goal(), Some(goal), "route must end on the far pad");

    // One replay through the same physics the planner used: the executor
    // starts at rest, carries position/velocity across each landing, and
    // arrives at the final pad. No intermediate replanning is allowed.
    let (at, ticks) = drive(&world, &table, start, goal);
    assert_eq!(at, goal, "the chained jumps did not land on the final pad");
    println!("three-gap chain cleared in {ticks} ticks with {jumps} jump edges");

    // Every intermediate pad must appear as a route node: the chain is real,
    // not one long leap the planner hallucinated.
    for z in [3, 4, 6, 7] {
        assert!(
            path.nodes.iter().any(|node| node.z == z && node.y == 0),
            "the route skipped over pad z={z}; a chain must land on every pad: {:?}",
            path.nodes
        );
    }
}

#[test]
fn real_course_platform_matches_batch_incremental_and_pilot_planning() {
    // Exact shape measured from the 1.21.1 InfiniteParkour map:
    // four take-off blocks, one empty z=2 column, one landing block at z=3.
    // Unlike flat(), remove the surrounding floor so a route cannot go around
    // the gap and accidentally make this a walking test.
    let table = table();
    let mut world = flat();
    for x in -16..=16 {
        for z in -16..=16 {
            world.set(x, -1, z, 0);
        }
    }
    for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1), (0, 3)] {
        world.set(x, -1, z, STONE);
    }

    let position = [0.5, 0.0, 0.5];
    let supported = Physics::new(&world, &table).supported(position);
    assert!(
        supported,
        "the teleported feet position overlaps the 2x2 start pad"
    );
    let initial = MovementState::new(position, [0.0; 3], supported);
    let goal = Node::new(0, 0, 3);
    let options = NavOptions {
        smooth_paths: false,
        ..NavOptions::default()
    };

    let mut batch = Navigator::with_options(&world, &table, options.clone());
    let batch_path = batch
        .find_path_from_state(initial, goal)
        .expect("batch preview must find the first real-map jump");
    assert_eq!(batch_path.goal(), Some(goal));
    assert_eq!(
        batch_path.edges.len(),
        2,
        "the course uses one pad transition and one gap crossing"
    );
    assert!(
        batch_path
            .edges
            .last()
            .is_some_and(|edge| edge.to == goal && edge.jump && edge.airborne),
        "the final edge onto the landing pad must be a simulated jump: {:?}",
        batch_path.edges
    );

    let mut incremental = Navigator::with_options(&world, &table, options.clone());
    let mut search = incremental
        .begin_path_search_from_state(initial, goal)
        .expect("persistent search must accept the same initial state");
    let incremental_path = loop {
        match incremental.advance_path_search(&mut search, 4) {
            SearchProgress::Pending { .. } => {}
            SearchProgress::Complete(path) => break path,
            SearchProgress::Failed(error) => {
                panic!("incremental search diverged from batch preview: {error}")
            }
        }
    };
    assert_eq!(incremental_path.nodes, batch_path.nodes);
    assert_eq!(incremental_path.ticks, batch_path.ticks);

    // The live protocol reports on_ground=false immediately after the map's
    // teleport. Pilot must normalize that flag from the same loaded collision
    // footprint before it starts the first-edge search.
    let mut pilot = Pilot::new(PilotConfig {
        nav: NavOptions {
            time_budget: Some(std::time::Duration::from_millis(250)),
            smooth_paths: false,
            ..NavOptions::default()
        },
        ..PilotConfig::default()
    });
    pilot.set_goal(goal);
    let first_tick = pilot.step_with_velocity(&world, &table, position, [0.0; 3], false);
    assert_ne!(
        first_tick,
        PilotStep::Failed,
        "Pilot must preserve the reachable first-edge frontier from a supported teleport"
    );
    assert!(pilot.error().is_none());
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
#[test]
fn an_air_turn_reaches_a_platform_the_straight_jump_misses() {
    // The move a parkour player actually makes: jump straight, then turn in the
    // air so the landing curves onto a platform that is offset from the take-off
    // line. A planner that can only jump dead straight has to declare this
    // unreachable, which is exactly the gap this test closes.
    let table = table();
    let mut world = flat();
    // Remove a wide band of floor so nothing straight can simply walk across.
    for z in -64..=64 {
        for x in 3..=7 {
            world.set(x, -1, z, 0);
        }
    }
    // One island, offset in Z from the take-off row, reachable only by curving.
    world.set(5, -1, 4, STONE);

    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(5, 0, 4))
        .expect("a curving jump must be findable");
    let turning = path
        .edges
        .iter()
        .filter(|edge| edge.air_turn != 0.0)
        .count();
    println!(
        "offset island route uses {} edges, {} of them air-steered",
        path.edges.len(),
        turning
    );

    // The replay must land where the plan claims, using the same physics.
    let (at, ticks) = drive(&world, &table, Node::new(0, 0, 0), Node::new(5, 0, 4));
    assert_eq!(at, Node::new(5, 0, 4), "did not land on the offset island");
    assert!(
        turning >= 1,
        "the route reached the island without any air steering, so this test is          not proving what it claims: {:?}",
        path.edges
    );
    println!("offset island reached in {ticks} ticks");
}

#[test]
fn a_straight_jump_is_still_preferred_when_it_works() {
    // Air steering is extra work for the executor, so it must not replace a
    // straight jump that already lands. A route with no need to curve should
    // contain no turning edges.
    let table = table();
    let mut world = flat();
    for z in -64..=64 {
        world.set(2, -1, z, 0);
    }
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(4, 0, 0))
        .expect("a one-block gap is pathable");
    let turning = path
        .edges
        .iter()
        .filter(|edge| edge.air_turn != 0.0)
        .count();
    println!(
        "straight gap route: {} edges, {turning} air-steered",
        path.edges.len()
    );
    assert_eq!(turning, 0, "a straight gap should not need air steering");
}

/// The point of `jump::search_jump`: any jump a player can clear must be
/// reachable by a concrete input sequence, with no strategy list in the way.
mod exact_input {
    use mcagent_nav::blocks::BlockTable;
    use mcagent_nav::jump::{JumpSearchConfig, search_jump};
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

    fn feet(x: i32, y: i32, z: i32) -> [f64; 3] {
        [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5]
    }

    fn clear_gap(gap: i32, target_x: i32) {
        let table = table();
        let mut world = flat();
        for z in -64..=64 {
            for x in 2..(2 + gap) {
                world.set(x, -1, z, 0);
            }
        }
        let start = feet(0, 0, 0);
        let target = feet(target_x, 0, 0);
        let solution = search_jump(
            &world,
            &table,
            start,
            [0.0; 3],
            true,
            target,
            JumpSearchConfig::default(),
        )
        .unwrap_or_else(|error| panic!("a {gap}-block gap must be jumpable: {error:?}"));

        // Replay through the same physics the planner used.
        let mut physics = Physics::new(&world, &table);
        let mut position = start;
        let mut velocity = [0.0, 0.0, 0.0];
        for input in &solution.ticks {
            let tick = physics.tick(
                position,
                velocity,
                mcagent_nav::physics::TickInput {
                    forward: input.forward,
                    strafe: input.strafe,
                    yaw: input.yaw,
                    jump: input.jump,
                    sneak: false,
                    sprint: input.sprint,
                    flying: false,
                },
            );
            position = tick.position;
            velocity = tick.velocity;
        }
        let dx = position[0] - target[0];
        let dz = position[2] - target[2];
        assert!(
            (dx * dx + dz * dz).sqrt() <= 1.0,
            "replay landed {position:?}, not on {target:?}"
        );
        println!(
            "{gap}-block gap cleared by {} input ticks",
            solution.ticks.len()
        );
    }

    #[test]
    fn a_one_block_gap_is_solved_from_inputs() {
        clear_gap(1, 4);
    }

    #[test]
    fn a_two_block_gap_is_solved_from_inputs() {
        clear_gap(2, 5);
    }

    #[test]
    fn a_three_block_gap_is_solved_from_inputs() {
        // Three blocks is the classic sprint-jump. A strategy table has to know
        // that; an input search just finds it.
        clear_gap(3, 6);
    }
}

/// End to end: the planner must *use* the exact search, not just have it.
#[test]
fn the_planner_falls_back_to_exact_inputs_for_a_curving_jump() {
    use mcagent_nav::astar::NavOptions;

    let table = table();
    let mut world = flat();
    // A gap wide enough that no straight jump from the take-off row reaches the
    // island, plus the island itself offset in Z so the landing needs a curve.
    for z in -64..=64 {
        for x in 3..=7 {
            world.set(x, -1, z, 0);
        }
    }
    world.set(5, -1, 4, STONE);

    let options = NavOptions {
        exact_jump_fallback: true,
        exact_jump_radius: 6,
        ..NavOptions::default()
    };
    let mut navigator = Navigator::with_options(&world, &table, options);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(5, 0, 4))
        .expect("the exact search must find a route to the offset island");
    let exact_edges = path.edges.iter().filter(|edge| edge.exact).count();
    println!(
        "offset island: {} edges, {exact_edges} from the exact search, {} exact sequences",
        path.edges.len(),
        path.exact_inputs.len()
    );
    assert!(
        exact_edges >= 1,
        "the planner did not use the exact search: {:?}",
        path.edges
    );
    assert_eq!(
        exact_edges,
        path.exact_inputs.len(),
        "every exact edge must carry its input sequence, or the executor cannot replay it"
    );
}

/// Diagnostic on the real Parkour Volcano geometry (see volcano_fixture.json).
/// A BFS over the same terrain reaches the goal in 30-34 cells with nine +1
/// steps; the live pilot exhausts ~2160 A* nodes without a route.
#[test]
fn real_volcano_geometry_route() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("volcano_fixture.json")).expect("fixture parses");
    let mut world = GridWorld::new(-64, 384);
    for cell in data["cells"].as_array().expect("cells array") {
        let x = cell[0].as_i64().unwrap() as i32;
        let y = cell[1].as_i64().unwrap() as i32;
        let z = cell[2].as_i64().unwrap() as i32;
        let state = cell[3].as_i64().unwrap() as i32;
        world.set(x, y, z, state);
    }
    let table = table();
    let start = Node::new(-1, 147, 85);
    let goal = Node::new(28, 150, 87);
    let mut navigator = Navigator::new(&world, &table);
    match navigator.find_path(start, goal) {
        Ok(path) => println!(
            "::notice title=volcano-diag::route found edges={} nodes={} expanded={}",
            path.edges.len(),
            path.nodes.len(),
            path.expanded
        ),
        Err(error) => println!("::notice title=volcano-diag::no route: {error:?}"),
    }
}

/// Acceptance on the real Parkour Volcano geometry, read from its Anvil chunks.
///
/// A BFS over the same terrain reaches the goal in ~34 cells with nine +1
/// steps, then a descending tail whose last move drops three blocks onto a
/// one-cell landing. Holding forward the whole way overshoots that cell, so
/// the strategy table needs a verified "release forward, then fall" edge.
#[test]
fn real_volcano_geometry_is_reachable() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("volcano_fixture.json")).expect("fixture parses");
    let mut world = GridWorld::new(-64, 384);
    for cell in data["cells"].as_array().expect("cells array") {
        world.set(
            cell[0].as_i64().unwrap() as i32,
            cell[1].as_i64().unwrap() as i32,
            cell[2].as_i64().unwrap() as i32,
            cell[3].as_i64().unwrap() as i32,
        );
    }
    let table = table();
    let start = Node::new(-1, 147, 85);
    let goal = Node::new(28, 150, 87);
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(start, goal)
        .unwrap_or_else(|error| panic!("no route over the real Volcano course: {error}"));
    println!(
        "::notice title=volcano::route edges={} expanded={}",
        path.edges.len(),
        path.expanded
    );
    let (at, ticks) = drive(&world, &table, start, goal);
    assert_eq!(at, goal, "executor did not land on the real goal cell");
    println!("::notice title=volcano::replayed in {ticks} ticks");
}

/// Which verified edges exist on the descending tail of the real course?
#[test]
fn real_volcano_brake_edges() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("volcano_fixture.json")).expect("fixture parses");
    let mut world = GridWorld::new(-64, 384);
    for cell in data["cells"].as_array().expect("cells array") {
        world.set(
            cell[0].as_i64().unwrap() as i32,
            cell[1].as_i64().unwrap() as i32,
            cell[2].as_i64().unwrap() as i32,
            cell[3].as_i64().unwrap() as i32,
        );
    }
    let table = table();
    for node in [
        Node::new(23, 156, 87),
        Node::new(24, 155, 87),
        Node::new(25, 155, 87),
        Node::new(26, 154, 87),
        Node::new(27, 153, 87),
        Node::new(28, 150, 87),
    ] {
        let mut navigator = Navigator::new(&world, &table);
        let edges = navigator.edge_destinations(node);
        let brake: Vec<_> = edges.iter().filter(|(_, f)| *f > 0).collect();
        let to_goal: Vec<_> = edges
            .iter()
            .filter(|(n, _)| *n == Node::new(28, 150, 87))
            .collect();
        println!(
            "::error title=brake-diag::{node:?}: total={} brake={:?} to_goal={:?}",
            edges.len(),
            brake,
            to_goal
        );
    }
}

/// Why were all brake-drop variants rejected from the last two cells?
/// Print the physical landing of every (forward, reverse) combination.
#[test]
fn real_volcano_brake_grid() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("volcano_fixture.json")).expect("fixture parses");
    let mut world = GridWorld::new(-64, 384);
    for cell in data["cells"].as_array().expect("cells array") {
        world.set(
            cell[0].as_i64().unwrap() as i32,
            cell[1].as_i64().unwrap() as i32,
            cell[2].as_i64().unwrap() as i32,
            cell[3].as_i64().unwrap() as i32,
        );
    }
    let table = table();
    for node in [Node::new(26, 154, 87), Node::new(27, 153, 87)] {
        let mut hits = Vec::new();
        for forward in [1, 2, 3, 4, 5, 6, 8, 10, 12] {
            for reverse in [0, 2, 4, 6, 8] {
                let mut navigator = Navigator::new(&world, &table);
                if let Some(to) = navigator.diagnose_brake_drop(node, (1, 0), forward, reverse) {
                    hits.push((forward, reverse, to));
                }
            }
        }
        println!(
            "::error title=brake-grid::{node:?}: hits={} {:?}",
            hits.len(),
            hits
        );
    }
}

/// Is a plain one-block step *down* even a verified edge? The course's tail
/// is a descending staircase; if the simulator cannot produce these, no
/// input-shape variant can reach the goal cell.
#[test]
fn real_volcano_downhill_edges() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("volcano_fixture.json")).expect("fixture parses");
    let mut world = GridWorld::new(-64, 384);
    for cell in data["cells"].as_array().expect("cells array") {
        world.set(
            cell[0].as_i64().unwrap() as i32,
            cell[1].as_i64().unwrap() as i32,
            cell[2].as_i64().unwrap() as i32,
            cell[3].as_i64().unwrap() as i32,
        );
    }
    let table = table();
    let pairs: &[(Node, Node)] = &[
        (Node::new(24, 155, 87), Node::new(25, 155, 87)),
        (Node::new(25, 155, 87), Node::new(26, 154, 87)),
        (Node::new(26, 154, 87), Node::new(27, 153, 87)),
        (Node::new(27, 153, 87), Node::new(28, 150, 87)),
        (Node::new(23, 156, 87), Node::new(24, 155, 87)),
    ];
    for &(a, b) in pairs {
        let mut navigator = Navigator::new(&world, &table);
        let verdict = match navigator.find_path(a, b) {
            Ok(path) => format!("OK edges={} expanded={}", path.edges.len(), path.expanded),
            Err(error) => format!("ERR {error:?}"),
        };
        let edges = Navigator::new(&world, &table);
        let _ = edges;
        println!("::error title=downhill-diag::{a:?}->{b:?}: {verdict}");
    }
}

/// Ground truth: what does the shared physics do when we simply hold forward
/// toward the descending tail? No strategy, no termination rules.
#[test]
fn real_volcano_hold_forward_trace() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("volcano_fixture.json")).expect("fixture parses");
    let mut world = GridWorld::new(-64, 384);
    for cell in data["cells"].as_array().expect("cells array") {
        world.set(
            cell[0].as_i64().unwrap() as i32,
            cell[1].as_i64().unwrap() as i32,
            cell[2].as_i64().unwrap() as i32,
            cell[3].as_i64().unwrap() as i32,
        );
    }
    let table = table();
    for node in [
        Node::new(25, 155, 87),
        Node::new(26, 154, 87),
        Node::new(27, 153, 87),
    ] {
        let mut navigator = Navigator::new(&world, &table);
        let trace = navigator.diagnose_move_trace(node, (1, 0));
        let brief: Vec<String> = trace
            .iter()
            .enumerate()
            .map(|(i, (p, g))| {
                format!(
                    "{}:({:.2},{:.2},{:.2}){}",
                    i,
                    p[0],
                    p[1],
                    p[2],
                    if *g { "G" } else { "a" }
                )
            })
            .collect();
        println!("::error title=trace-diag::{node:?}: {}", brief.join(" "));
    }
}
