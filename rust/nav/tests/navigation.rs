//! Navigation tests: the planner must agree with the executor, and must refuse
//! everything it cannot prove.
//!
//! Every assertion here is about a *behaviour*, not about a number of nodes
//! visited. A test that only checks "a path exists" would pass for a planner that
//! routes straight through a wall, so the tests below check where the route
//! actually goes.

use mcagent_nav::astar::{NavOptions, Navigator, Node, PathError};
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
fn find_path_to_any_minimizes_measured_ticks_across_reachable_goals() {
    let table = table();
    let world = flat();
    let start = Node::new(0, 0, 0);
    let goals = [
        Node::new(10, 0, -4),
        Node::new(10, 0, 0),
        Node::new(10, 0, 4),
    ];

    let mut multi_goal = Navigator::new(&world, &table);
    let chosen = multi_goal
        .find_path_to_any(start, &goals)
        .expect("at least one goal is reachable");
    assert!(
        goals.contains(&chosen.goal().expect("path has a terminal node")),
        "the route must end at one of the requested interaction positions"
    );

    let mut best_ticks = u32::MAX;
    for goal in goals {
        let mut single_goal = Navigator::new(&world, &table);
        let path = single_goal
            .find_path(start, goal)
            .expect("each flat-world goal is reachable");
        best_ticks = best_ticks.min(path.ticks);
    }
    assert_eq!(
        chosen.ticks, best_ticks,
        "multi-goal search must choose the minimum measured travel cost"
    );
}

#[test]
fn incremental_multi_goal_search_matches_the_synchronous_minimum() {
    let table = table();
    let world = flat();
    let start = Node::new(0, 0, 0);
    let goals = [
        Node::new(10, 0, -4),
        Node::new(10, 0, 0),
        Node::new(10, 0, 4),
    ];

    let mut synchronous = Navigator::new(&world, &table);
    let expected = synchronous
        .find_path_to_any(start, &goals)
        .expect("at least one goal is reachable");

    let mut first_view = Navigator::new(&world, &table);
    let mut search = first_view
        .begin_path_search_to_any(start, &goals)
        .expect("the region search starts");
    let mut previous_expanded = 0;
    let mut batches = 0;
    loop {
        // A fresh Navigator represents a new client-tick world view. The A*
        // frontier and goal set must survive without borrowing that view.
        let mut navigator = Navigator::new(&world, &table);
        match navigator.advance_path_search(&mut search, 2) {
            mcagent_nav::astar::SearchProgress::Pending { expanded } => {
                assert!(
                    expanded - previous_expanded <= 2,
                    "one tick expands no more than two fresh nodes"
                );
                previous_expanded = expanded;
                batches += 1;
            }
            mcagent_nav::astar::SearchProgress::Complete(actual) => {
                assert_eq!(actual.goal(), expected.goal());
                assert_eq!(actual.nodes, expected.nodes);
                assert_eq!(actual.edges, expected.edges);
                assert_eq!(actual.exact_inputs, expected.exact_inputs);
                assert_eq!(actual.ticks, expected.ticks);
                assert!(batches >= 2, "the region search spans bounded batches");
                break;
            }
            mcagent_nav::astar::SearchProgress::Failed(error) => {
                panic!("incremental multi-goal search failed: {error}");
            }
        }
    }
}

#[test]
fn find_path_to_any_discards_unstandable_goals_without_faking_a_route() {
    let table = table();
    let world = flat();
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path_to_any(
            Node::new(0, 0, 0),
            &[Node::new(8, 8, 0), Node::new(6, 0, 0)],
        )
        .expect("the second goal is a valid standing position");
    assert_eq!(path.goal(), Some(Node::new(6, 0, 0)));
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

#[test]
fn incremental_search_matches_synchronous_search_across_world_views() {
    let table = table();
    let world = flat();
    let start = Node::new(0, 0, 0);
    let goal = Node::new(20, 0, 0);
    let expected = Navigator::new(&world, &table)
        .find_path(start, goal)
        .expect("the flat route is reachable");

    let mut initial = Navigator::new(&world, &table);
    let mut search = initial
        .begin_path_search(start, goal)
        .expect("the incremental search starts");
    let mut previous_expanded = 0;
    let mut batches = 0;
    loop {
        // A fresh Navigator models the live session rebuilding its short-lived
        // world view each tick. The frontier itself must not borrow that view.
        let mut navigator = Navigator::new(&world, &table);
        match navigator.advance_path_search(&mut search, 2) {
            mcagent_nav::astar::SearchProgress::Pending { expanded } => {
                assert!(
                    expanded - previous_expanded <= 2,
                    "one tick expanded at most two nodes"
                );
                previous_expanded = expanded;
                batches += 1;
            }
            mcagent_nav::astar::SearchProgress::Complete(actual) => {
                assert_eq!(actual.nodes, expected.nodes);
                assert_eq!(actual.edges, expected.edges);
                assert_eq!(actual.exact_inputs, expected.exact_inputs);
                assert_eq!(actual.ticks, expected.ticks);
                assert!(batches >= 2, "the route spans multiple bounded batches");
                break;
            }
            mcagent_nav::astar::SearchProgress::Failed(error) => {
                panic!("incremental search failed unexpectedly: {error}");
            }
        }
    }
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
        // Facing is (-sin yaw, cos yaw); normalise and compare.
        let effective_yaw = edge.yaw + if edge.airborne { edge.air_turn } else { 0.0 };
        let rad = effective_yaw.to_radians();
        let facing = (-rad.sin(), rad.cos());
        let length = (dx * dx + dz * dz).sqrt();
        if length < 1e-9 {
            continue;
        }
        let dot = (facing.0 * dx + facing.1 * dz) / length;
        assert!(
            dot > 0.9,
            "edge {index} yaw {} + air_turn {} does not point from {from:?} to {:?} (dot {dot})",
            edge.yaw,
            edge.air_turn,
            edge.to
        );
    }
}
