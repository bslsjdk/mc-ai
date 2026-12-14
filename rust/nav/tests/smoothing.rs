//! Path smoothing: the executor must get long, sprinted, physically verified
//! edges on open ground, without inventing shortcuts through walls.

use mcagent_nav::astar::{MovementState, NavOptions, Navigator, Node};
use mcagent_nav::blocks::BlockTable;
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

#[test]
fn state_aware_path_uses_off_center_position_and_live_forward_velocity() {
    use mcagent_nav::Physics;
    use mcagent_nav::exec::{Executor, ExecutorConfig, Step};

    let table = table();
    let world = flat();
    let goal = Node::new(10, 0, 0);
    let initial = MovementState::new([0.82, 0.0, 0.18], [0.25, 0.0, 0.009], true);

    let mut moving_nav = Navigator::new(&world, &table);
    let moving_path = moving_nav
        .find_path_from_state(initial, goal)
        .expect("an off-centre, supported start is valid");
    assert_eq!(
        moving_path.edges.len(),
        1,
        "open ground should be one continuous sprint from the live pose"
    );
    let edge = moving_path.edges[0];
    assert!(edge.sprint, "the state-aware shortcut should sprint");

    // The heading must be aimed from the actual feet position, not the start
    // cell centre. The non-zero z offset makes the expected yaw measurably
    // different from a canonical +X edge.
    let dx = f64::from(goal.x) + 0.5 - initial.position[0];
    let dz = f64::from(goal.z) + 0.5 - initial.position[2];
    let expected_yaw = (-dx).atan2(dz).to_degrees();
    assert!(
        (edge.yaw - expected_yaw).abs() < 1.0e-6,
        "edge yaw {} must target the destination from the actual pose ({expected_yaw})",
        edge.yaw
    );
    assert!(
        (edge.yaw + 90.0).abs() > 1.0,
        "the off-centre start should not be rounded back to a cardinal heading"
    );

    let mut rest_nav = Navigator::new(&world, &table);
    let rest_path = rest_nav
        .find_path_from_state(MovementState::new(initial.position, [0.0; 3], true), goal)
        .expect("the same pose with zero velocity is also valid");
    assert!(
        moving_path.ticks < rest_path.ticks,
        "forward initial velocity should reduce the physically simulated route cost: moving {} vs rest {}",
        moving_path.ticks,
        rest_path.ticks
    );

    // Replay the exact planned edge from the same observed state. The
    // executor and an independent physics instance must agree every tick.
    let mut executor = Executor::start(
        ExecutorConfig::default(),
        moving_path,
        initial.position,
        initial.on_ground,
    );
    executor.sync_authoritative_state(initial.position, initial.velocity, initial.on_ground);
    let mut physics = Physics::new(&world, &table);
    let mut position = initial.position;
    let mut velocity = initial.velocity;
    let mut arrived = false;
    for _ in 0..200 {
        match executor.step(&world, &table) {
            Step::Move(movement) => {
                let tick = physics.tick(position, velocity, movement.input);
                position = tick.position;
                velocity = tick.velocity;
                assert_eq!(
                    executor.position(),
                    position,
                    "planner/executor initial-state replay diverged"
                );
                executor.sync_authoritative_state(position, velocity, tick.on_ground);
            }
            Step::EdgeDone { .. } => {
                executor.sync_authoritative_state(position, velocity, true);
            }
            Step::Arrived { at } => {
                assert_eq!(at, goal);
                arrived = true;
                break;
            }
            Step::Stuck { edge, ticks, .. } => {
                panic!("state-aware edge got stuck at {edge} after {ticks} ticks");
            }
        }
    }
    assert!(arrived, "the state-aware edge must be executable");
}

#[test]
fn two_edge_straight_route_is_smoothed_from_live_kinematics() {
    use mcagent_nav::exec::{Executor, ExecutorConfig, Step};

    let table = table();
    let world = flat();
    let goal = Node::new(2, 0, 0);
    let initial = MovementState::new([0.82, 0.0, 0.18], [0.25, 0.0, 0.009], true);

    // The cell graph needs two adjacent moves to cover this distance. With
    // smoothing disabled, those are separate edges and would cause an
    // unnecessary stop at the intermediate cell.
    let raw_options = NavOptions {
        smooth_paths: false,
        ..NavOptions::default()
    };
    let mut raw_nav = Navigator::with_options(&world, &table, raw_options);
    let raw_path = raw_nav
        .find_path_from_state(initial, goal)
        .expect("the two-cell route is reachable");
    assert!(
        raw_path.edges.len() >= 2,
        "the raw cell route should have multiple edges: {:?}",
        raw_path.edges
    );

    // The optimized path must use the real off-centre pose and current
    // momentum, not restart from the centre of the first block.
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path_from_state(initial, goal)
        .expect("the continuous shortcut is physically reachable");
    assert_eq!(
        path.edges.len(),
        1,
        "two adjacent straight edges should become one continuous move: {:?}",
        path.edges
    );
    let edge = path.edges[0];
    assert_eq!(edge.to, goal);
    assert!(
        edge.sprint && !edge.jump,
        "the direct route should remain a grounded sprint: {edge:?}"
    );

    let dx = f64::from(goal.x) + 0.5 - initial.position[0];
    let dz = f64::from(goal.z) + 0.5 - initial.position[2];
    let expected_yaw = (-dx).atan2(dz).to_degrees();
    assert!(
        (edge.yaw - expected_yaw).abs() < 1.0e-6,
        "the shortcut must aim from the player's live position: {} vs {expected_yaw}",
        edge.yaw
    );

    let mut executor = Executor::start(
        ExecutorConfig::default(),
        path,
        initial.position,
        initial.on_ground,
    );
    executor.sync_authoritative_state(initial.position, initial.velocity, initial.on_ground);
    let mut final_position = None;
    for _ in 0..80 {
        match executor.step(&world, &table) {
            Step::Move(_) | Step::EdgeDone { .. } => {}
            Step::Arrived { at } => {
                assert_eq!(at, goal);
                final_position = Some(executor.position());
                break;
            }
            Step::Stuck { edge, ticks, .. } => {
                panic!("short continuous route stuck at edge {edge} after {ticks} ticks")
            }
        }
    }

    let final_position = final_position.expect("the executor must finish the short route");
    assert_eq!(final_position[0].floor() as i32, goal.x);
    assert_eq!(final_position[2].floor() as i32, goal.z);
    assert!(
        (final_position[0] - (f64::from(goal.x) + 0.5)).abs() > 0.05,
        "the player should enter the goal cell without seeking its centre: {final_position:?}"
    );
}

#[test]
fn a_sprint_shortcut_finishes_on_entering_the_goal_cell_not_at_its_centre() {
    use mcagent_nav::Physics;

    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let start = Node::new(0, 0, 0);
    let goal = Node::new(12, 0, 0);
    let path = navigator
        .find_path(start, goal)
        .expect("flat ground is reachable");
    assert_eq!(
        path.edges.len(),
        1,
        "open ground should be one continuous sprint"
    );
    let edge = path.edges[0];
    let mut physics = Physics::new(&world, &table);
    let mut position = navigator.start_position(start);
    let mut velocity = [0.0; 3];
    let mut jumped = false;
    let plan = edge.plan();
    for tick in 0..edge.duration {
        let input = plan.input(tick, &mut jumped, physics.in_liquid(position));
        let state = physics.tick(position, velocity, input);
        position = state.position;
        velocity = state.velocity;
    }
    assert_eq!(position[0].floor() as i32, goal.x);
    assert!(
        (position[0] - (f64::from(goal.x) + 0.5)).abs() > 0.05,
        "the sprint should not add an artificial centre-seeking stop: {position:?}"
    );
    assert!(
        physics.supported(position),
        "the edge arrival must retain footprint support"
    );
}

#[test]
fn a_long_straight_line_becomes_few_sprinted_edges() {
    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(12, 0, 0))
        .expect("flat ground is reachable");
    assert!(
        path.edges.len() <= 3,
        "12 blocks of open ground should collapse to a few edges, got {}: {:?}",
        path.edges.len(),
        path.edges
    );
    assert!(
        path.edges.iter().any(|edge| edge.sprint && !edge.jump),
        "a level shortcut must sprint without jumping: {:?}",
        path.edges
    );
    assert_eq!(path.goal(), Some(Node::new(12, 0, 0)));
    assert!(
        path.edges
            .iter()
            .all(|edge| !edge.airborne && edge.duration > 0),
        "shortcut edges must be grounded and take real ticks: {:?}",
        path.edges
    );
}

#[test]
fn footprint_overlap_keeps_a_player_grounded_at_a_block_edge() {
    use mcagent_nav::Physics;

    let table = table();
    let mut world = GridWorld::new(-64, 384);
    world.set(0, 0, 0, STONE);
    let physics = Physics::new(&world, &table);

    // The centre is already over the empty neighbouring cell, but 0.05 blocks
    // of the player's 0.6-wide footprint still overlaps the supporting block.
    assert!(physics.supported([1.25, 1.0, 0.5]));
    // Move the whole footprint clear of the block: support must disappear.
    assert!(!physics.supported([1.31, 1.0, 0.5]));
}

#[test]
fn smoothing_can_be_turned_off() {
    let table = table();
    let world = flat();
    let options = NavOptions {
        smooth_paths: false,
        ..NavOptions::default()
    };
    let mut navigator = Navigator::with_options(&world, &table, options);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(12, 0, 0))
        .expect("flat ground is reachable");
    assert!(
        path.edges.len() >= 10,
        "without smoothing each block is its own edge, got {}",
        path.edges.len()
    );
    assert!(
        path.edges.iter().all(|edge| !edge.sprint),
        "plain walk edges never sprint: {:?}",
        path.edges
    );
}

#[test]
fn a_wall_in_the_way_is_never_smoothed_through() {
    let table = table();
    let mut world = flat();
    // A full-height but short wall across the direct line: long enough that a
    // straight shortcut would have to pass through stone, short enough that the
    // detour stays cheap. The point is "smoothing never crosses the wall", not
    // "the planner can detour 40 blocks", which would just burn CI seconds.
    world.fill((6, 0, -6), (6, 4, 6), STONE);
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(12, 0, 0))
        .expect("the finite wall can be walked around");
    for (index, edge) in path.edges.iter().enumerate() {
        let from = path.nodes[index];
        // No single edge may cross the wall's column *within its z span*:
        // that would have to pass through stone, which the replay rejects.
        // Crossing x=6 at z=-7 is a legal detour around the wall's end.
        let within_wall = (-6..=6).contains(&from.z) && (-6..=6).contains(&edge.to.z);
        if from.x < 6 && edge.to.x > 6 && within_wall {
            panic!("a shortcut crossed the wall: {:?} -> {:?}", from, edge.to);
        }
    }
}

#[test]
fn a_sprint_shortcut_is_physically_replayed_through_a_doorway() {
    use mcagent_nav::Physics;

    let table = table();
    let mut world = flat();
    // A two-block-high opening through an otherwise solid wall.
    world.fill((5, 0, -8), (5, 4, 8), STONE);
    world.set(5, 0, 0, 0);
    world.set(5, 1, 0, 0);

    let start = Node::new(0, 0, 0);
    let goal = Node::new(10, 0, 0);
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(start, goal)
        .expect("the open doorway is traversable");

    assert_eq!(
        path.nodes,
        vec![start, goal],
        "the straight route should be smoothed"
    );
    assert_eq!(path.edges.len(), 1);
    let edge = path.edges[0];
    assert!(
        edge.sprint && !edge.jump,
        "the shortcut is a grounded sprint"
    );
    let plan = edge.plan();

    // Independently replay the exact input sequence used by the executor.
    let mut physics = Physics::new(&world, &table);
    let mut position = navigator.start_position(start);
    let mut velocity = [0.0, 0.0, 0.0];
    let mut jumped = false;
    let mut crossed_opening = false;
    for tick in 0..edge.duration {
        let input = plan.input(tick, &mut jumped, physics.in_liquid(position));
        let simulated = physics.tick(position, velocity, input);
        position = simulated.position;
        velocity = simulated.velocity;
        assert!(simulated.on_ground, "shortcut unexpectedly left the ground");
        assert!(
            physics.free(position),
            "replayed shortcut overlapped geometry at {position:?}"
        );
        if (5.0..6.0).contains(&position[0]) {
            crossed_opening = true;
            assert!(
                (0.2..=0.8).contains(&position[2]),
                "player crossed outside the one-block doorway: {position:?}"
            );
        }
    }
    assert!(crossed_opening, "replay never crossed the doorway plane");
    assert_eq!(
        position[0].floor() as i32,
        edge.to.x,
        "the sprint must finish inside its destination cell: {position:?}"
    );
    assert_eq!(
        position[2].floor() as i32,
        edge.to.z,
        "the sprint must finish inside its destination cell: {position:?}"
    );
    assert!(
        physics.supported(position),
        "the player's footprint must still have floor support at arrival: {position:?}"
    );
}

#[test]
fn a_smoothed_edge_still_points_at_its_destination() {
    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(10, 0, 10))
        .expect("diagonal ground is reachable");
    for (index, edge) in path.edges.iter().enumerate() {
        let from = path.nodes[index];
        let dx = f64::from(edge.to.x - from.x);
        let dz = f64::from(edge.to.z - from.z);
        // The heading held on arrival: an air-steered edge takes off along `yaw`
        // and curves, so its take-off yaw is not the travel direction.
        let heading = edge.turned_yaw().unwrap_or(edge.yaw);
        let rad = heading.to_radians();
        let facing = (-rad.sin(), rad.cos());
        let length = (dx * dx + dz * dz).sqrt();
        if length < 1e-9 {
            continue;
        }
        let dot = (facing.0 * dx + facing.1 * dz) / length;
        assert!(
            dot > 0.9,
            "edge {index} heading {heading} does not point from {from:?} to {:?} (dot {dot})",
            edge.to
        );
    }
}

#[test]
fn a_smoothed_path_can_be_replayed_end_to_end() {
    // A shortcut is a new kind of edge: a level, *sprinting* walk that spans
    // several cells. Planning it is not enough — the executor must actually be
    // able to replay it and arrive, or the bot reports a fast route and then
    // stands still. This closes that gap.
    use mcagent_nav::exec::{Executor, ExecutorConfig, Step};

    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let start = Node::new(0, 0, 0);
    let goal = Node::new(14, 0, 0);
    let path = navigator
        .find_path(start, goal)
        .expect("flat ground is reachable");
    assert!(
        path.edges.len() < 14,
        "a 14-block straight line should be smoothed, got {} edges",
        path.edges.len()
    );
    assert!(
        path.edges.iter().any(|edge| edge.sprint),
        "the smoothed route should contain a sprint edge: {:?}",
        path.edges
    );

    let position = navigator.start_position(start);
    let mut executor = Executor::start(ExecutorConfig::default(), path, position, true);
    let mut ticks = 0u32;
    loop {
        match executor.step(&world, &table) {
            Step::Arrived { at } => {
                assert_eq!(at, goal, "replay must end at the goal");
                break;
            }
            Step::Stuck {
                edge, ticks: spent, ..
            } => panic!("a smoothed edge got stuck at edge {edge} after {spent} ticks"),
            Step::EdgeDone { .. } | Step::Move(_) => {}
        }
        ticks += 1;
        assert!(ticks < 2000, "replay did not terminate");
    }
}

/// Replay a path to completion with the standalone executor and count the ticks
/// it takes to arrive. No authoritative samples: the executor's own physics is
/// the oracle, which is exactly how the two paths below can be compared fairly.
fn replay_ticks(
    world: &mcagent_nav::world::GridWorld,
    table: &BlockTable,
    path: mcagent_nav::Path,
    position: [f64; 3],
    goal: Node,
) -> u32 {
    use mcagent_nav::exec::{Executor, ExecutorConfig, Step};
    let mut executor = Executor::start(ExecutorConfig::default(), path, position, true);
    let mut ticks = 0u32;
    loop {
        match executor.step(world, table) {
            Step::Arrived { at } => {
                assert_eq!(at, goal, "replay must end at the goal");
                return ticks;
            }
            Step::Stuck { edge, .. } => {
                panic!("path got stuck at edge {edge} during the speed comparison")
            }
            Step::EdgeDone { .. } | Step::Move(_) => {}
        }
        ticks += 1;
        assert!(ticks < 4000, "replay did not terminate");
    }
}

#[test]
fn smoothing_makes_a_long_straight_run_noticeably_faster() {
    // The whole point of smoothing is speed: "the bot runs without stopping at
    // every cell and sprints instead of walking". A test that only checks the
    // edge count or arrival would pass even if someone regressed the sprint
    // back to a walk and the bot quietly got slower. This pins the actual cost.
    use mcagent_nav::astar::NavOptions;

    let table = table();
    let world = flat();
    let start = Node::new(0, 0, 0);
    let goal = Node::new(24, 0, 0);

    let mut smooth = Navigator::new(&world, &table);
    let smooth_path = smooth
        .find_path(start, goal)
        .expect("smoothed route exists");
    assert!(
        smooth_path.edges.iter().any(|edge| edge.sprint),
        "the fast route must actually contain a sprint edge"
    );
    let position = smooth.start_position(start);

    let raw_options = NavOptions {
        smooth_paths: false,
        ..NavOptions::default()
    };
    let mut raw_nav = Navigator::with_options(&world, &table, raw_options);
    let raw_path = raw_nav.find_path(start, goal).expect("raw route exists");

    let smooth_ticks = replay_ticks(&world, &table, smooth_path, position, goal);
    let raw_ticks = replay_ticks(&world, &table, raw_path, position, goal);

    assert!(
        smooth_ticks < raw_ticks,
        "sprinting shortcut ({smooth_ticks} ticks) must beat the walk-every-cell route ({raw_ticks} ticks)"
    );
    // A sprint is 1.3x the terminal speed of a walk. Demand a real margin so a
    // accidental partial regression cannot hide as "technically faster".
    assert!(
        smooth_ticks * 100 < raw_ticks * 92,
        "the gain should be substantial: smoothed {smooth_ticks} vs raw {raw_ticks} ticks"
    );
}

#[test]
fn an_oblique_open_route_uses_one_continuous_sprint_without_centre_seeking() {
    use mcagent_nav::Physics;

    let table = table();
    let world = flat();
    let start = Node::new(0, 0, 0);
    let goal = Node::new(16, 0, 24);
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(start, goal)
        .expect("the long oblique route is physically reachable");

    assert_eq!(
        path.edges.len(),
        1,
        "an unobstructed 24-edge route should be one verified continuous movement: {:?}",
        path.edges
    );
    let edge = path.edges[0];
    assert!(
        edge.sprint && !edge.jump,
        "the level route should run, not stop for block-by-block walking: {edge:?}"
    );
    let nearest_45_degrees = (edge.yaw / 45.0).round() * 45.0;
    assert!(
        (edge.yaw - nearest_45_degrees).abs() > 5.0,
        "the heading should follow the actual oblique target, not snap to an 8-way grid: {}",
        edge.yaw
    );

    let mut physics = Physics::new(&world, &table);
    let mut position = navigator.start_position(start);
    let mut velocity = [0.0; 3];
    let mut jumped = false;
    let plan = edge.plan();
    for tick in 0..edge.duration {
        let input = plan.input(tick, &mut jumped, physics.in_liquid(position));
        let state = physics.tick(position, velocity, input);
        position = state.position;
        velocity = state.velocity;
        assert!(
            state.on_ground,
            "the open-ground sprint must remain grounded"
        );
        assert!(
            physics.free(position),
            "the continuous footprint must not intersect terrain: {position:?}"
        );
    }

    assert_eq!(
        (position[0].floor() as i32, position[2].floor() as i32),
        (goal.x, goal.z),
        "the edge must finish inside the requested destination cell: {position:?}"
    );
    assert!(
        physics.supported(position),
        "the player's actual footprint must still overlap a supporting floor: {position:?}"
    );
    let centre_dx = position[0] - (f64::from(goal.x) + 0.5);
    let centre_dz = position[2] - (f64::from(goal.z) + 0.5);
    assert!(
        centre_dx.hypot(centre_dz) > 0.05,
        "arrival must not require the player's feet to reach the block centre: {position:?}"
    );
}
