//! The pilot: plan, walk, notice, replan — end to end.
//!
//! [`mcagent_nav::exec`] was tested against paths handed to it directly. This suite
//! tests the layer above, where the plan is made *inside* the loop and the loop can
//! therefore fail in ways a fixed path cannot: it can fail to plan, it can plan
//! something it then cannot walk, and it can walk a route that a changed world
//! invalidates halfway.
//!
//! The central case is [`a_goal_reached_after_the_world_changes_mid_route`]: the
//! pilot is walking a clear route, a wall appears in front of it, and it has to
//! notice and go around. That is the difference between a bot that works on a test
//! map and one that works in a game where players build things.

use mcagent_nav::astar::Node;
use mcagent_nav::blocks::BlockTable;
use mcagent_nav::pilot::{Pilot, PilotConfig, PilotError, PilotStep};
use mcagent_nav::world::GridWorld;

const STONE: i32 = 1;
const SLAB: i32 = 11_164;

fn table() -> BlockTable {
    BlockTable::builtin().expect("embedded block table compiles")
}

fn flat() -> GridWorld {
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    world
}

/// Drive the pilot with a static world, returning the final position.
fn drive(
    world: &GridWorld,
    table: &BlockTable,
    goal: Node,
    start: [f64; 3],
) -> Result<([f64; 3], u32), String> {
    let mut pilot = Pilot::new(PilotConfig::default());
    pilot.set_goal(goal);
    let mut position = start;
    let mut velocity = [0.0; 3];
    for tick in 0..6_000 {
        match pilot.step(world, table, position, true) {
            PilotStep::Planning => {}
            PilotStep::Move(tick_move) => {
                // Re-simulate with the same physics the executor used, so the loop
                // is closed: the position fed back in is the one the movement
                // actually produces, not an assumption.
                position = simulate(world, table, position, &mut velocity, tick_move.input);
            }
            PilotStep::EdgeDone => {}
            PilotStep::Arrived(_) => return Ok((position, tick)),
            PilotStep::Failed => {
                return Err(match pilot.error() {
                    Some(error) => format!("{error}"),
                    None => "failed without a reason".to_owned(),
                });
            }
        }
    }
    Err("did not finish in 6000 ticks".to_owned())
}

fn simulate(
    world: &GridWorld,
    table: &BlockTable,
    position: [f64; 3],
    velocity: &mut [f64; 3],
    input: mcagent_nav::TickInput,
) -> [f64; 3] {
    // Rebuild the short-lived world view each tick, but preserve motion state.
    // Resetting velocity here would model a player who brakes to zero every tick.
    let tick = mcagent_nav::Physics::new(world, table).tick(position, *velocity, input);
    *velocity = tick.velocity;
    tick.position
}

#[test]
fn a_long_route_yields_planning_before_returning_movement() {
    let table = table();
    let world = flat();
    let mut pilot = Pilot::new(PilotConfig::default());
    pilot.set_goal(Node::new(20, 0, 0));

    assert_eq!(
        pilot.step(&world, &table, [0.5, 0.0, 0.5], true),
        PilotStep::Planning
    );
    assert_eq!(pilot.planning_expanded(), Some(4));

    let next = pilot.step(&world, &table, [0.5, 0.0, 0.5], true);
    assert!(
        matches!(next, PilotStep::Planning | PilotStep::Move(_)),
        "the next tick either advances planning or starts the route, got {next:?}"
    );
    assert!(
        pilot
            .planning_expanded()
            .is_none_or(|expanded| expanded <= 8),
        "one call adds at most four more expansions"
    );
}

#[test]
fn pilot_selects_and_reports_the_cheapest_reachable_region_goal() {
    let table = table();
    let world = flat();
    let goals = [
        Node::new(10, 0, -4),
        Node::new(10, 0, 0),
        Node::new(10, 0, 4),
    ];
    let mut pilot = Pilot::new(PilotConfig::default());
    assert!(pilot.set_goal_candidates(goals.to_vec()));

    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0; 3];
    for _ in 0..2_000 {
        match pilot.step(&world, &table, position, true) {
            PilotStep::Planning | PilotStep::EdgeDone => {}
            PilotStep::Move(tick) => {
                position = simulate(&world, &table, position, &mut velocity, tick.input);
            }
            PilotStep::Arrived(at) => {
                assert!(
                    goals.contains(&at),
                    "the chosen destination is in the legal goal set"
                );
                assert_eq!(pilot.resolved_goal(), Some(at));
                return;
            }
            PilotStep::Failed => {
                panic!(
                    "a flat-world region goal must be reachable: {:?}",
                    pilot.error()
                );
            }
        }
    }
    panic!("Pilot did not arrive at one of the region goals");
}

#[test]
fn a_flat_goal_is_reached_and_reported() {
    let table = table();
    let world = flat();
    let (position, ticks) =
        drive(&world, &table, Node::new(6, 0, 0), [0.5, 0.0, 0.5]).expect("flat ground");
    assert!(
        (position[0] - 6.5).abs() < 1.5,
        "the player is at the goal column, x = {}",
        position[0]
    );
    assert!(ticks > 0, "and it took ticks to get there");
}

#[test]
fn a_goal_inside_a_wall_is_snapped_to_the_floor_beside_it() {
    // Callers ask for the block they want to stand *on*, which is one above the
    // legal spot, or for a block that happens to be inside a wall. Snapping is the
    // difference between an error and a route.
    let table = table();
    let mut world = flat();
    for y in 0..3 {
        world.set(4, y, 4, STONE);
    }
    let mut pilot = Pilot::new(PilotConfig::default());
    pilot.set_goal(Node::new(4, 0, 4));
    let mut position = [0.5, 0.0, 0.5];
    let mut arrived = None;
    let mut velocity = [0.0; 3];
    for _ in 0..4_000 {
        match pilot.step(&world, &table, position, true) {
            PilotStep::Planning => {}
            PilotStep::Move(tick) => {
                position = simulate(&world, &table, position, &mut velocity, tick.input);
            }
            PilotStep::EdgeDone => {}
            PilotStep::Arrived(at) => {
                arrived = Some(at);
                break;
            }
            PilotStep::Failed => break,
        }
    }
    let at = arrived.expect("the goal should snap to a neighbouring cell");
    assert_ne!(
        at,
        Node::new(4, 0, 4),
        "the snapped goal is not the wall cell itself"
    );
    assert!(
        at.x.abs_diff(4) <= 2 && at.z.abs_diff(4) <= 2,
        "and it is still near the requested spot, got ({}, {}, {})",
        at.x,
        at.y,
        at.z
    );
}

#[test]
fn a_goal_on_top_of_a_slab_is_reached_on_top_of_it() {
    let table = table();
    let mut world = flat();
    for x in 2..8 {
        for z in -2..=2 {
            world.set(x, 0, z, SLAB);
        }
    }
    let (position, _) = drive(&world, &table, Node::new(5, 0, 0), [0.5, 0.0, 0.5])
        .expect("a slab platform is walkable");
    assert!(
        position[1] > 0.4,
        "the player is standing on the slabs, y = {}",
        position[1]
    );
}

#[test]
fn an_unreachable_goal_fails_with_the_planners_reason() {
    // Not "no path found" as a bare string: the caller needs to tell "the goal is
    // inside a wall" apart from "there is a wall in the way".
    let table = table();
    let mut world = flat();
    world.set(0, 0, 8, STONE);
    let config = PilotConfig {
        goal_snap_radius: 0,
        ..PilotConfig::default()
    };
    let mut pilot = Pilot::new(config);
    pilot.set_goal(Node::new(0, 0, 8));
    let error = match pilot.step(&world, &table, [0.5, 0.0, 0.5], true) {
        PilotStep::Failed => pilot
            .error()
            .cloned()
            .expect("planner failure has a reason"),
        other => panic!("a solid goal with snapping disabled must fail, got {other:?}"),
    };
    assert!(
        matches!(error, PilotError::NoPath(_)),
        "and the reason is the planner's, got {error:?}"
    );
}

#[test]
fn a_goal_reached_after_the_world_changes_mid_route() {
    // The case the whole pilot exists for. The route is planned on clear ground;
    // then a wall appears in the middle of it. A blind executor walks into the wall
    // until its budget runs out. The pilot has to notice, replan, and go around.
    //
    // The wall is built with a gap on one side, so a route exists — this is not a
    // test of giving up, it is a test of recovering.
    let table = table();
    let mut world = flat();
    let mut pilot = Pilot::new(PilotConfig::default());
    pilot.set_goal(Node::new(10, 0, 0));
    let mut position = [0.5, 0.0, 0.5];

    let mut built = false;
    let mut arrived = None;
    let mut velocity = [0.0; 3];
    for _ in 0..8_000 {
        // Once the player is committed and moving, drop a wall across the route
        // with a single gap at z = 5.
        if !built && position[0] > 2.5 {
            for z in -6..=6 {
                if z == 5 {
                    continue;
                }
                for y in 0..3 {
                    world.set(5, y, z, STONE);
                }
            }
            built = true;
        }
        match pilot.step(&world, &table, position, true) {
            PilotStep::Planning => {}
            PilotStep::Move(tick) => {
                position = simulate(&world, &table, position, &mut velocity, tick.input);
            }
            PilotStep::EdgeDone => {}
            PilotStep::Arrived(at) => {
                arrived = Some(at);
                break;
            }
            PilotStep::Failed => break,
        }
    }
    assert!(
        built,
        "the wall was actually built, so the test is not vacuous"
    );
    let at = arrived.unwrap_or_else(|| {
        panic!(
            "the pilot should route around a new wall, ended at ({}, {}, {}), error {:?}",
            position[0],
            position[1],
            position[2],
            pilot.error()
        )
    });
    assert!(at.x >= 9, "and it did reach the far side, at x = {}", at.x);
    assert!(
        pilot.stats().replans > 0,
        "by replanning at least once, stats {:?}",
        pilot.stats()
    );
}

#[test]
fn an_invalidated_route_is_replanned_from_the_new_position() {
    // What a server correction does: the caller knows the player moved, the pilot
    // does not. `invalidate` is how that knowledge gets in.
    let table = table();
    let world = flat();
    let mut pilot = Pilot::new(PilotConfig::default());
    pilot.set_goal(Node::new(12, 0, 0));
    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0; 3];
    for _ in 0..6 {
        if let PilotStep::Move(tick) = pilot.step(&world, &table, position, true) {
            position = simulate(&world, &table, position, &mut velocity, tick.input);
        }
    }
    // The server says the player is somewhere else, and the caller tells the pilot.
    position = [12.5, 0.0, 6.5];
    velocity = [0.0; 3];
    pilot.invalidate();

    // From there the goal is a short walk; the pilot must not keep replaying the
    // old route from the old position.
    let mut arrived = false;
    for _ in 0..2_000 {
        match pilot.step(&world, &table, position, true) {
            PilotStep::Planning => {}
            PilotStep::Move(tick) => {
                position = simulate(&world, &table, position, &mut velocity, tick.input);
            }
            PilotStep::Arrived(_) => {
                arrived = true;
                break;
            }
            PilotStep::Failed => break,
            PilotStep::EdgeDone => {}
        }
    }
    assert!(arrived, "the pilot recovered from the correction");
    assert!(
        (position[0] - 12.5).abs() < 2.0,
        "and walked to the goal from the corrected position, x = {}",
        position[0]
    );
}

#[test]
fn giving_up_is_reported_with_a_position_and_a_count() {
    // A pilot that replans without a bound is indistinguishable from a stuck bot
    // except that it burns CPU. This pins the bound and its reporting.
    let table = table();
    let mut world = flat();
    let config = PilotConfig {
        max_replans: 0,
        ..PilotConfig::default()
    };
    let mut pilot = Pilot::new(config);
    pilot.set_goal(Node::new(30, 0, 0));

    // Start a valid route, then put a wall directly in front of the active edge.
    // With a zero replan budget, the first confirmed stall must become GaveUp.
    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0; 3];
    let mut first_tick = None;
    for _ in 0..200 {
        match pilot.step(&world, &table, position, true) {
            PilotStep::Planning | PilotStep::EdgeDone => {}
            PilotStep::Move(tick) => {
                first_tick = Some(tick);
                break;
            }
            PilotStep::Arrived(_) => panic!("the distant goal must not already be reached"),
            PilotStep::Failed => panic!("a clear flat world must produce a route"),
        }
    }
    let first_tick = first_tick.expect("incremental planning eventually produces movement");
    position = simulate(&world, &table, position, &mut velocity, first_tick.input);
    for y in 0..3 {
        world.set(1, y, 0, STONE);
    }

    let mut failed = None;
    for _ in 0..100 {
        match pilot.step(&world, &table, position, true) {
            PilotStep::Planning => {}
            PilotStep::Move(tick) => {
                position = simulate(&world, &table, position, &mut velocity, tick.input);
            }
            PilotStep::Failed => {
                failed = pilot.error().cloned();
                break;
            }
            PilotStep::Arrived(_) => panic!("the wall must prevent arrival"),
            PilotStep::EdgeDone => {}
        }
    }
    match failed {
        Some(PilotError::GaveUp { replans, .. }) => {
            assert_eq!(
                replans, 1,
                "the first failed edge exhausts a zero-replan budget"
            );
        }
        other => panic!("a blocked edge must exhaust the replan budget, got {other:?}"),
    }
    assert!(pilot.is_failed(), "and the pilot stays failed");
    assert_eq!(
        pilot.step(&world, &table, position, true),
        PilotStep::Failed,
        "a failed pilot does not resume on its own"
    );
}

#[test]
fn a_frozen_authoritative_player_is_never_predicted_to_the_goal() {
    let table = table();
    let world = flat();
    let config = PilotConfig {
        max_replans: 1,
        ..PilotConfig::default()
    };
    let mut pilot = Pilot::new(config);
    pilot.set_goal(Node::new(8, 0, 0));

    // The host keeps reporting the same authoritative position even though the
    // Pilot continues to return predicted movement inputs. The internal model
    // must not turn those inputs into a false arrival.
    let position = [0.5, 0.0, 0.5];
    for _ in 0..500 {
        match pilot.step(&world, &table, position, true) {
            PilotStep::Planning | PilotStep::Move(_) | PilotStep::EdgeDone => {}
            PilotStep::Arrived(at) => {
                panic!("a frozen player cannot arrive at {at:?}");
            }
            PilotStep::Failed => break,
        }
    }
    assert!(
        pilot.is_failed(),
        "a frozen player exhausts the bounded replan budget"
    );
    assert!(
        matches!(pilot.error(), Some(PilotError::GaveUp { replans: 2, .. })),
        "the failure reports the bounded replan count, got {:?}",
        pilot.error()
    );
}

#[test]
fn already_standing_on_the_goal_arrives_without_moving() {
    let table = table();
    let world = flat();
    let mut pilot = Pilot::new(PilotConfig::default());
    pilot.set_goal(Node::new(3, 0, 3));
    let first = pilot.step(&world, &table, [3.5, 0.0, 3.5], true);
    assert!(
        matches!(first, PilotStep::Arrived(_)),
        "standing on the goal is an arrival, not a plan with no edges, got {first:?}"
    );
    assert_eq!(pilot.stats().plans, 0, "and no route was needed");
}
