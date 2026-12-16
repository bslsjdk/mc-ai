//! Navigation tests: the planner must agree with the executor, and must refuse
//! everything it cannot prove.
//!
//! Every assertion here is about a *behaviour*, not about a number of nodes
//! visited. A test that only checks "a path exists" would pass for a planner that
//! routes straight through a wall, so the tests below check where the route
//! actually goes.

use mcagent_nav::astar::{MovementState, NavOptions, Navigator, Node, PathError, SearchProgress};
use mcagent_nav::blocks::BlockTable;
use mcagent_nav::world::GridWorld;

const STONE: i32 = 1;
const WATER: i32 = 80;
const LAVA: i32 = 96;

fn table() -> BlockTable {
    BlockTable::builtin().expect("embedded block table compiles")
}

fn flat() -> GridWorld {
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    world
}

/// A deliberately small floor for the "no path" tests. The point is that the
/// barrier spans every standable cell, not that the planner gets to search a
/// 129x129 grid before concluding that. Outside these bounds `block_state`
/// returns air at y=-1, so there is no floor to stand on and the search stops —
/// which keeps the NoPath verdict genuine instead of budget-induced.
fn small_flat() -> GridWorld {
    let mut world = GridWorld::new(-4, 8);
    for x in -4..=16 {
        for z in -8..=8 {
            world.set(x, -1, z, STONE);
        }
    }
    world
}

#[test]
fn persistent_state_search_advances_in_bounded_batches_and_matches_batch_astar() {
    let table = table();
    let world = flat();
    let start = MovementState::new([0.5, 0.0, 0.5], [0.0; 3], true);
    let goal = Node::new(8, 0, 0);

    let mut incremental = Navigator::new(&world, &table);
    let mut search = incremental
        .begin_path_search_from_state(start, goal)
        .expect("a valid state can start a persistent search");

    let mut pending_batches = 0usize;
    let path = loop {
        match incremental.advance_path_search(&mut search, 1) {
            SearchProgress::Pending { expanded } => {
                pending_batches += 1;
                assert_eq!(expanded, search.expanded());
            }
            SearchProgress::Complete(path) => break path,
            SearchProgress::Failed(error) => panic!("incremental search failed: {error}"),
        }
    };
    assert!(
        pending_batches > 0,
        "one-node batches must preserve the frontier across calls"
    );
    assert_eq!(path.start(), Some(Node::new(0, 0, 0)));
    assert_eq!(path.goal(), Some(goal));

    let mut batch = Navigator::new(&world, &table);
    let expected = batch
        .find_path_from_state(start, goal)
        .expect("the same state must be reachable in batch mode");
    assert_eq!(path.ticks, expected.ticks);
    assert_eq!(path.edges, expected.edges);
    assert_eq!(path.exact_inputs.len(), expected.exact_inputs.len());
}

#[test]
fn persistent_multi_goal_search_selects_the_lowest_tick_cost_goal() {
    let table = table();
    let world = flat();
    let start = MovementState::new([0.5, 0.0, 0.5], [0.0; 3], true);
    let goals = [
        Node::new(10, 0, -4),
        Node::new(4, 0, 0),
        Node::new(10, 0, 4),
    ];

    let mut incremental = Navigator::new(&world, &table);
    let mut search = incremental
        .begin_path_search_to_any_from_state(start, &goals)
        .expect("at least one region goal is legal");
    let path = loop {
        match incremental.advance_path_search(&mut search, 2) {
            SearchProgress::Pending { .. } => {}
            SearchProgress::Complete(path) => break path,
            SearchProgress::Failed(error) => panic!("multi-goal search failed: {error}"),
        }
    };
    let chosen = path.goal().expect("a region path has a terminal node");
    assert!(goals.contains(&chosen), "A* must end at a requested goal");

    let mut best_ticks = u32::MAX;
    for goal in goals {
        let mut single = Navigator::new(&world, &table);
        let candidate = single
            .find_path_from_state(start, goal)
            .expect("each flat-world candidate is reachable");
        best_ticks = best_ticks.min(candidate.ticks);
    }
    assert_eq!(
        path.ticks, best_ticks,
        "the first region goal popped from the A* frontier must minimize measured ticks"
    );
}

#[test]
fn a_jump_edge_survives_the_blocked_move_early_stop() {
    // The one-block hole spans the whole loaded z range, so there is no way
    // around it: the only route uses a jump edge. This guards the simulate_move
    // early stop from rejecting a *legal* jump that briefly returns over its
    // starting cell on take-off.
    let table = table();
    let mut world = flat();
    for z in -64..=64 {
        world.set(4, -1, z, 0);
    }
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(8, 0, 0))
        .expect("a one-block channel must be jumpable");
    assert!(
        path.edges.iter().any(|edge| edge.jump),
        "crossing a full-width channel requires a jump edge: {:?}",
        path.edges
    );
    assert!(
        path.nodes.iter().any(|node| node.x > 4),
        "the route must reach the far bank: {:?}",
        path.nodes
    );
}

#[test]
fn an_unreachable_goal_still_reports_no_path() {
    // Pairs with the jump test: a wall that cannot be jumped must still be
    // reported unreachable after the early stop, not silently accepted.
    let table = table();
    let mut world = flat();
    world.fill((4, 0, -64), (4, 6, 64), STONE);
    let mut navigator = Navigator::new(&world, &table);
    let result = navigator.find_path(Node::new(0, 0, 0), Node::new(8, 0, 0));
    assert!(
        result.is_err(),
        "a full-height wall cannot be crossed: {result:?}"
    );
}

#[test]
fn a_straight_walk_on_flat_ground_is_planned() {
    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let start = Node::new(0, 0, 0);
    let goal = Node::new(10, 0, 0);
    let path = navigator
        .find_path(start, goal)
        .expect("flat walk is reachable");
    assert_eq!(path.start(), Some(start));
    assert_eq!(path.goal(), Some(goal));
    assert!(
        path.edges.iter().all(|edge| !edge.airborne),
        "flat ground needs no jumps: {:?}",
        path.edges
    );
    assert!(path.ticks > 0, "a path costs time");
    assert!(
        (path.horizontal_length() - 10.0).abs() < 1e-6,
        "the route should cover 10 blocks, got {}",
        path.horizontal_length()
    );
}

#[test]
fn the_route_is_a_chain_of_adjacent_blocks() {
    let table = table();
    let world = flat();
    // This tests the raw cell-by-cell graph. Long verified shortcut edges are a
    // separate concern, covered by tests/smoothing.rs.
    let options = NavOptions {
        smooth_paths: false,
        ..NavOptions::default()
    };
    let mut navigator = Navigator::with_options(&world, &table, options);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(6, 0, 6))
        .expect("diagonal walk is reachable");
    for pair in path.nodes.windows(2) {
        let gap = pair[0].horizontal_gap(pair[1]);
        assert!(
            gap <= 4,
            "consecutive nodes {:?} and {:?} are {gap} blocks apart",
            pair[0],
            pair[1]
        );
        assert!(
            gap >= 1,
            "consecutive nodes must be distinct: {:?}",
            pair[0]
        );
    }
    // Every node in the chain must be somewhere the player can actually stand.
    for node in &path.nodes {
        assert!(
            navigator.is_standable(*node),
            "{node:?} is not standable but appears in the route"
        );
    }
}

#[test]
fn a_one_block_hole_is_crossed_by_a_jump_or_avoided() {
    let table = table();
    let mut world = flat();
    // A single-block hole at x = 4 along the direct line.
    world.set(4, -1, 0, 0);
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(8, 0, 0))
        .expect("a one-block hole must not make the goal unreachable");
    assert!(
        path.nodes.iter().all(|node| *node != Node::new(4, 0, 0)),
        "the route must not include the hole as a standing node: {:?}",
        path.nodes
    );
    assert_eq!(path.goal(), Some(Node::new(8, 0, 0)));
}

#[test]
fn a_wall_forces_the_route_around_it() {
    let table = table();
    let mut world = flat();
    // A three-high wall at x = 5 spanning z = -6..=6. It is finite, so the route
    // must leave the corridor and go around one of its ends.
    world.fill((5, 0, -6), (5, 2, 6), STONE);
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(10, 0, 0))
        .expect("the wall is finite, so a detour exists");
    // The assertion is about the wall's footprint, not about x = 5 alone: passing
    // x = 5 beyond the end of the wall is exactly the correct behaviour.
    for node in &path.nodes {
        let inside_wall = node.x == 5 && (-6..=6).contains(&node.z);
        assert!(!inside_wall, "node {node:?} sits inside the wall");
    }
    assert!(
        path.nodes.iter().any(|node| node.z.abs() > 6),
        "the detour must go around the end of the wall: {:?}",
        path.nodes
    );
}

#[test]
fn a_wall_spanning_the_whole_loaded_area_has_no_route() {
    let table = table();
    // Every standable cell is cut in two by the wall: no route exists. A small
    // world keeps the exhaustive no-path search cheap; the verdict is still
    // genuine because there is no floor to stand on beyond the wall's ends.
    let mut world = small_flat();
    world.fill((5, 0, -8), (5, 5, 8), STONE);
    let mut navigator = Navigator::new(&world, &table);
    let error = navigator
        .find_path(Node::new(0, 0, 0), Node::new(10, 0, 0))
        .expect_err("a wall across the whole world cannot be crossed");
    assert!(
        matches!(error, PathError::NoPath { .. }),
        "expected NoPath, got {error:?}"
    );
}

#[test]
fn a_sealed_room_reports_no_path_instead_of_inventing_one() {
    let table = table();
    let mut world = flat();
    // Seal a 3x3 room around the start with a full-height ring.
    for x in -2i32..=2 {
        for z in -2i32..=2 {
            if x.abs() == 2 || z.abs() == 2 {
                world.fill((x, 0, z), (x, 3, z), STONE);
            }
        }
    }
    let mut navigator = Navigator::new(&world, &table);
    let error = navigator
        .find_path(Node::new(0, 0, 0), Node::new(10, 0, 0))
        .expect_err("a sealed room has no exit");
    assert!(
        matches!(error, PathError::NoPath { .. }),
        "expected NoPath, got {error:?}"
    );
}

#[test]
fn unloaded_terrain_is_not_walkable() {
    let table = table();
    // Unloaded column spans every standable cell, so no route can cross it.
    // Small world keeps the exhaustive no-path search cheap; outside the floor
    // there is nothing to stand on, so the verdict is not budget-induced.
    let mut world = small_flat();
    for z in -8..=8 {
        for y in -1..=1 {
            world.set(5, y, z, 0);
            world.mark_unloaded(5, y, z);
        }
    }
    let mut navigator = Navigator::new(&world, &table);
    let error = navigator
        .find_path(Node::new(0, 0, 0), Node::new(10, 0, 0))
        .expect_err("the only route runs through unloaded chunks");
    assert!(
        matches!(error, PathError::NoPath { .. }),
        "expected NoPath for unloaded terrain, got {error:?}"
    );
}

#[test]
fn a_search_waits_for_unloaded_chunks_and_resumes_from_its_breakpoint() {
    let table = table();
    let mut world = small_flat();
    // A wall of columns the client has not received yet, spanning every
    // standable height. Unloaded terrain is treated as solid, so the only
    // route crosses it.
    for z in -8..=8 {
        for y in -1..=1 {
            world.mark_unloaded(6, y, z);
        }
    }
    let start = MovementState::new([0.5, 0.0, 0.5], [0.0; 3], true);
    let goal = Node::new(10, 0, 0);
    let mut navigator = Navigator::new(&world, &table);
    let mut search = navigator
        .begin_path_search_from_state(start, goal)
        .expect("a valid start can begin a search even if the far side is unloaded");

    let mut slices = 0usize;
    while !search.is_waiting_for_world() {
        slices += 1;
        assert!(
            slices < 2_000,
            "the search never reached the unloaded boundary"
        );
        match navigator.advance_path_search(&mut search, 4) {
            SearchProgress::Pending { .. } => {}
            SearchProgress::Failed(error) => {
                panic!("unloaded terrain must be a wait, not a verdict: {error}")
            }
            SearchProgress::Complete(_) => {
                panic!("no route exists while the middle columns are unloaded")
            }
        }
    }
    let expanded_while_waiting = search.expanded();

    // The chunks arrive. The same search must pick up at the breakpoint
    // instead of reporting NoPath or starting over from node zero.
    drop(navigator);
    for z in -8..=8 {
        for y in -1..=1 {
            world.mark_loaded(6, y, z);
        }
    }
    let mut navigator = Navigator::new(&world, &table);
    let path = loop {
        match navigator.advance_path_search(&mut search, 4) {
            SearchProgress::Pending { .. } => {}
            SearchProgress::Complete(path) => break path,
            SearchProgress::Failed(error) => {
                panic!("the search must resume once the chunks arrive: {error}")
            }
        }
    };
    assert_eq!(path.goal(), Some(goal));
    assert_eq!(path.start(), Some(Node::new(0, 0, 0)));
    assert!(
        path.expanded >= expanded_while_waiting,
        "the frontier was kept, not rebuilt: {} -> {}",
        expanded_while_waiting,
        path.expanded
    );
}

#[test]
fn a_one_block_tunnel_is_rejected_because_the_player_is_two_tall() {
    let table = table();
    let mut world = flat();
    // Build a solid wall with a one-block-high gap at y=0, x=3.
    world.fill((3, 0, -8), (3, 3, 8), STONE);
    world.set(3, 0, 0, 0);
    // The gap is 1 high and the player is 1.8, so it must not be used.
    let mut navigator = Navigator::new(&world, &table);
    let result = navigator.find_path(Node::new(0, 0, 0), Node::new(6, 0, 0));
    match result {
        Err(PathError::NoPath { .. }) => {}
        Ok(path) => {
            assert!(
                path.nodes.iter().all(|node| !(node.x == 3 && node.z == 0)),
                "the route squeezed through a one-block gap: {:?}",
                path.nodes
            );
        }
        Err(other) => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn lava_is_refused_even_when_it_would_be_the_shortest_route() {
    let table = table();
    let mut world = flat();
    // Replace the direct corridor with lava, keeping a solid path around it.
    world.fill((3, 0, -1), (5, 0, 1), LAVA);
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(8, 0, 0))
        .expect("a detour around the lava exists");
    assert!(
        path.nodes.iter().all(|node| {
            let x = node.x;
            let z = node.z;
            !(3..=5).contains(&x) || !(-1..=1).contains(&z)
        }),
        "the route went through lava: {:?}",
        path.nodes
    );
}

#[test]
fn water_is_crossed_when_allowed_and_avoided_when_forbidden() {
    let table = table();
    let mut world = flat();
    // A real channel: the banks stand on stone at y=-1, the channel floor is one
    // block lower at y=-2 and is filled with water at y=-1 and y=0. A player has
    // to walk in, sink, swim across holding jump, and climb the far bank. Note the
    // channel has a floor — water over a hole is a bottomless pit, not a crossing.
    for z in -64..=64 {
        for x in 4..=5 {
            world.set(x, -1, z, WATER);
            world.set(x, 0, z, WATER);
            world.set(x, -2, z, STONE);
        }
    }

    let mut allowed = Navigator::new(&world, &table);
    let path = allowed
        .find_path(Node::new(0, 0, 0), Node::new(9, 0, 0))
        .expect("water can be swum");
    assert_eq!(path.goal(), Some(Node::new(9, 0, 0)));
    assert!(
        path.nodes
            .windows(2)
            .any(|pair| pair[0].x <= 3 && pair[1].x >= 6),
        "the route must contain a simulated edge crossing the full water channel: {:?}",
        path.nodes
    );

    let strict = NavOptions {
        forbid_water: true,
        ..NavOptions::default()
    };
    let mut forbidden = Navigator::with_options(&world, &table, strict);
    let result = forbidden.find_path(Node::new(0, 0, 0), Node::new(9, 0, 0));
    assert!(
        result.is_err(),
        "with water forbidden and no bridge, there is no route: {result:?}"
    );
}

#[test]
fn a_deep_drop_is_refused() {
    let table = table();
    let mut world = GridWorld::new(-64, 384);
    // A plateau at y=10 for the start, and a floor at y=0 far below.
    world.fill((-8, 9, -8), (8, 9, 8), STONE);
    world.fill((-8, -1, -8), (8, -1, 8), STONE);
    // The edge is at x = 9: beyond it there is only the y=0 floor.
    let mut navigator = Navigator::new(&world, &table);
    let result = navigator.find_path(Node::new(0, 10, 0), Node::new(20, 0, 0));
    // Either there is no route at all, or the route never falls more than the
    // allowed three blocks at once.
    if let Ok(path) = result {
        for pair in path.nodes.windows(2) {
            let drop = pair[0].y - pair[1].y;
            assert!(
                drop <= 3,
                "the route dropped {drop} blocks between {:?} and {:?}",
                pair[0],
                pair[1]
            );
        }
    }
}

#[test]
fn a_goal_that_is_not_standable_is_reported_rather_than_approximated() {
    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    // The block above the floor is free but has no floor under it at y=5.
    let error = navigator
        .find_path(Node::new(0, 0, 0), Node::new(4, 5, 0))
        .expect_err("a floating goal is not a standing position");
    assert!(
        matches!(error, PathError::GoalNotStanding(_)),
        "expected GoalNotStanding, got {error:?}"
    );
}

#[test]
fn snapping_finds_the_floor_when_the_caller_asks_for_the_block_above_it() {
    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    // Callers often pass the block they want to stand *on*, not *in*.
    let snapped = navigator
        .snap_to_standing(Node::new(4, 1, 0), 3)
        .expect("the floor below is a legal standing spot");
    assert_eq!(snapped, Node::new(4, 0, 0));
}

#[test]
fn a_route_through_a_doorway_is_planned_through_the_gap() {
    let table = table();
    let mut world = flat();
    // A wall with a two-block-high doorway at z=0.
    world.fill((5, 0, -8), (5, 4, 8), STONE);
    world.set(5, 0, 0, 0);
    world.set(5, 1, 0, 0);
    // Raw graph: assert the route passes through the gap cell by cell. A
    // smoothed route can cross the doorway as one edge and need not list x=5.
    let options = NavOptions {
        smooth_paths: false,
        ..NavOptions::default()
    };
    let mut navigator = Navigator::with_options(&world, &table, options);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(10, 0, 0))
        .expect("the doorway is passable");
    assert!(
        path.nodes.iter().any(|node| node.x == 5 && node.z == 0),
        "the route must pass through the doorway: {:?}",
        path.nodes
    );
}

#[test]
fn the_node_budget_is_enforced_and_reported() {
    let table = table();
    let world = flat();
    let options = NavOptions {
        node_budget: 5,
        ..NavOptions::default()
    };
    let mut navigator = Navigator::with_options(&world, &table, options);
    // The goal has to be inside the loaded area (the flat world covers -64..=64)
    // or the failure would be GoalNotStanding rather than an exhausted budget.
    let error = navigator
        .find_path(Node::new(0, 0, 0), Node::new(60, 0, 60))
        .expect_err("a 60-block goal cannot be solved in five expansions");
    match error {
        PathError::NoPath { expanded, budget } => {
            assert_eq!(budget, 5);
            assert!(expanded > 0, "the search must have expanded something");
        }
        other => panic!("expected NoPath, got {other:?}"),
    }
}

/// A wall-clock budget must never be reported as "no path".
///
/// The distinction is the whole point: `node_budget` is a *work* limit and its
/// exhaustion is a real verdict, while the clock is a property of the machine.
/// A planner that folded the two together would tell the caller a reachable
/// goal is unreachable whenever the phone was busy, and the caller would have no
/// way to tell that apart from the truth.
#[test]
fn a_wall_clock_budget_is_reported_as_a_timeout_not_as_no_path() {
    let table = table();
    let world = flat();
    let options = NavOptions {
        // Zero means the very first budget check fires. The goal is reachable,
        // so the only honest outcome is a timeout.
        time_budget: Some(std::time::Duration::from_millis(0)),
        ..NavOptions::default()
    };
    let mut navigator = Navigator::with_options(&world, &table, options);
    let error = navigator
        .find_path(Node::new(0, 0, 0), Node::new(60, 0, 60))
        .expect_err("a zero-millisecond budget cannot finish this search");
    match error {
        PathError::TimedOut { expanded, .. } => {
            assert!(expanded > 0, "the search must have expanded something");
        }
        other => panic!("expected TimedOut, got {other:?}"),
    }
}

/// The same query that timed out must still succeed with no clock attached.
///
/// This is what makes the timeout honest rather than a disguised failure: it
/// proves the goal was reachable all along and only the clock stopped it.
#[test]
fn a_timed_out_search_still_reaches_the_same_goal_when_given_time() {
    let table = table();
    let world = flat();
    let reachable = Node::new(60, 0, 60);

    let tight = NavOptions {
        time_budget: Some(std::time::Duration::from_millis(0)),
        ..NavOptions::default()
    };
    let mut impatient = Navigator::with_options(&world, &table, tight);
    let timed_out = impatient
        .find_path(Node::new(0, 0, 0), reachable)
        .expect_err("a zero-millisecond budget must time out");
    assert!(
        matches!(timed_out, PathError::TimedOut { .. }),
        "expected TimedOut, got {timed_out:?}"
    );

    let mut patient = Navigator::with_options(&world, &table, NavOptions::default());
    let path = patient
        .find_path(Node::new(0, 0, 0), reachable)
        .expect("the same goal is reachable without a clock");
    assert_eq!(path.goal(), Some(reachable));
}

#[test]
fn planning_is_deterministic() {
    let table = table();
    let world = flat();
    let mut first = Navigator::new(&world, &table);
    let mut second = Navigator::new(&world, &table);
    let a = first
        .find_path(Node::new(0, 0, 0), Node::new(7, 0, 5))
        .expect("reachable");
    let b = second
        .find_path(Node::new(0, 0, 0), Node::new(7, 0, 5))
        .expect("reachable");
    assert_eq!(a.nodes, b.nodes, "the same query must give the same route");
    assert_eq!(a.ticks, b.ticks);
}

#[test]
fn every_edge_yaw_points_at_its_destination() {
    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(5, 0, 5))
        .expect("reachable");
    for (index, edge) in path.edges.iter().enumerate() {
        let from = path.nodes[index];
        let dx = f64::from(edge.to.x - from.x);
        let dz = f64::from(edge.to.z - from.z);
        // Facing is (-sin yaw, cos yaw); normalise and compare. For an
        // air-steered edge the take-off yaw deliberately does not point at the
        // destination - the curve does the work - so compare the heading the
        // player is actually holding when the edge ends.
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
