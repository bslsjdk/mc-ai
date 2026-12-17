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
            PilotStep::Move(tick_move) => {
                // Re-simulate with the same physics the executor used, so the loop
                // is closed: the position fed back in is the one the movement
                // actually produces, not an assumption.
                position = simulate(world, table, position, &mut velocity, tick_move.input);
            }
            // A `Retrying` tick means the planner spent its wall-clock budget
            // and sent nothing. The loop must just tick again, not treat it as a
            // verdict. Counting it as an attempt would let a slow machine fail a
            // route that is perfectly walkable.
            PilotStep::EdgeDone | PilotStep::Retrying => {}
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
fn long_planning_keeps_its_frontier_and_expands_on_later_ticks() {
    let table = table();
    let world = flat();
    let config = PilotConfig {
        goal_snap_radius: 0,
        ..PilotConfig::default()
    };
    let mut pilot = Pilot::new(config);
    pilot.set_goal(Node::new(40, 0, 0));
    let position = [0.5, 0.0, 0.5];

    assert_eq!(
        pilot.step(&world, &table, position, true),
        PilotStep::Retrying,
        "a long query should yield instead of blocking one client tick"
    );
    let mut previous = pilot
        .planning_expanded()
        .expect("a pending search retains its A* frontier");
    assert!(previous > 0);

    for _ in 0..128 {
        match pilot.step(&world, &table, position, true) {
            PilotStep::Retrying => {
                let expanded = pilot
                    .planning_expanded()
                    .expect("pending planning must keep the frontier alive");
                assert!(
                    expanded > previous,
                    "the persistent frontier must make progress: {previous} -> {expanded}"
                );
                previous = expanded;
            }
            PilotStep::Move(_) => return,
            PilotStep::EdgeDone | PilotStep::Arrived(_) => {
                panic!("a distant goal cannot complete without a movement tick")
            }
            PilotStep::Failed => panic!(
                "incremental planning failed unexpectedly: {:?}",
                pilot.error()
            ),
        }
    }
    panic!("incremental planning did not produce a first movement within 128 ticks");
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
            PilotStep::Move(tick) => {
                position = simulate(&world, &table, position, &mut velocity, tick.input);
            }
            PilotStep::EdgeDone | PilotStep::Retrying => {}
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

/// A planner that runs out of wall clock must not end the navigation.
///
/// The tick loop calls the pilot on a 50 ms cadence. If a planning tick overruns
/// its budget, the only correct response is "nothing this tick, try again" -
/// because the alternative is telling the caller a reachable goal is
/// unreachable, and a phone under load would do that constantly. This test
/// pins the difference: `Retrying` (still alive) versus `Failed` (a verdict).
#[test]
fn an_out_of_time_plan_retries_instead_of_failing_the_route() {
    let table = table();
    let world = flat();
    let config = PilotConfig {
        nav: mcagent_nav::astar::NavOptions {
            // Zero milliseconds: every plan attempt exhausts the budget on its
            // first check, so the pilot cannot possibly have a route yet.
            time_budget: Some(std::time::Duration::from_millis(0)),
            ..mcagent_nav::astar::NavOptions::default()
        },
        ..PilotConfig::default()
    };
    let mut pilot = Pilot::new(config);
    pilot.set_goal(Node::new(20, 0, 0));

    for attempt in 0..5 {
        let step = pilot.step(&world, &table, [0.5, 0.0, 0.5], true);
        // `Move` is also acceptable: the planner may find a route that needs no
        // search at all before the clock is consulted. What must never happen is
        // `Failed`, because that would report a reachable goal as unreachable.
        assert_ne!(
            step,
            PilotStep::Failed,
            "attempt {attempt} must not fail: a timeout is not a verdict"
        );
        assert!(
            !pilot.is_failed(),
            "attempt {attempt} must leave the pilot alive for the next tick"
        );
    }

    // And the goal survives: the same pilot still works once it has time.
    let mut patient = Pilot::new(PilotConfig::default());
    patient.set_goal(Node::new(20, 0, 0));
    let mut first_move = None;
    for _ in 0..128 {
        match patient.step(&world, &table, [0.5, 0.0, 0.5], true) {
            PilotStep::Move(tick) => {
                first_move = Some(tick);
                break;
            }
            PilotStep::Retrying => {}
            PilotStep::EdgeDone => panic!("the initial edge cannot finish before movement"),
            PilotStep::Arrived(_) => panic!("a distant goal cannot arrive without movement"),
            PilotStep::Failed => panic!("the patient pilot failed: {:?}", patient.error()),
        }
    }
    assert!(
        first_move.is_some(),
        "an unconstrained pilot must eventually produce movement while preserving its frontier"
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
            PilotStep::Move(tick) => {
                position = simulate(&world, &table, position, &mut velocity, tick.input);
            }
            PilotStep::EdgeDone | PilotStep::Retrying => {}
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
fn a_long_route_is_planned_while_the_verified_prefix_is_already_walking() {
    let table = table();
    let world = flat();
    let config = PilotConfig {
        goal_snap_radius: 0,
        walk_while_planning: true,
        expansions_per_tick: 1,
        ..PilotConfig::default()
    };
    let mut pilot = Pilot::new(config);
    pilot.set_goal(Node::new(40, 0, 0));
    let mut position = [0.5, 0.0, 0.5];
    let mut velocity = [0.0; 3];
    let mut moved_before_finish = false;
    let mut arrived = false;
    for _ in 0..8_000 {
        match pilot.step_with_velocity(&world, &table, position, velocity, true) {
            PilotStep::Move(tick) => {
                if pilot.planning_expanded().is_some() {
                    moved_before_finish = true;
                }
                position = simulate(&world, &table, position, &mut velocity, tick.input);
            }
            PilotStep::EdgeDone | PilotStep::Retrying => {}
            PilotStep::Arrived(_) => {
                arrived = true;
                break;
            }
            PilotStep::Failed => panic!("pilot failed: {:?}", pilot.error()),
        }
    }
    assert!(arrived, "the pilot must reach the far goal");
    assert!(
        moved_before_finish,
        "the prefix must be walked while the frontier is still expanding"
    );
    assert!(
        pilot.stats().plans >= 1,
        "the pilot planned the route itself: {:?}",
        pilot.stats()
    );
    assert!(
        pilot.stats().replans <= 2,
        "a quiet walk must not replan per leg: {:?}",
        pilot.stats()
    );
    assert!(position[0] > 38.0, "ended at x = {}", position[0]);
}

#[test]
fn a_goal_in_unloaded_terrain_is_waited_for_not_rejected() {
    let table = table();
    let mut world = flat();
    for x in 18..=22 {
        for z in -3..=3 {
            for y in -1..=1 {
                world.mark_unloaded(x, y, z);
            }
        }
    }
    let config = PilotConfig {
        goal_snap_radius: 2,
        ..PilotConfig::default()
    };
    let mut pilot = Pilot::new(config);
    pilot.set_goal(Node::new(20, 0, 0));
    let step = pilot.step(&world, &table, [0.5, 0.0, 0.5], true);
    assert_ne!(
        step,
        PilotStep::Failed,
        "a goal whose chunk has not arrived is not a planning failure"
    );
    assert!(
        pilot.error().is_none(),
        "no error while waiting: {:?}",
        pilot.error()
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
            PilotStep::Move(tick) => {
                position = simulate(&world, &table, position, &mut velocity, tick.input);
            }
            PilotStep::Arrived(_) => {
                arrived = true;
                break;
            }
            PilotStep::Failed => break,
            PilotStep::EdgeDone | PilotStep::Retrying => {}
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
    for _ in 0..128 {
        match pilot.step(&world, &table, position, true) {
            PilotStep::Move(tick) => {
                first_tick = Some(tick);
                break;
            }
            PilotStep::Retrying => {}
            PilotStep::EdgeDone => panic!("a fresh executor cannot finish an edge before movement"),
            PilotStep::Arrived(_) => panic!("the distant goal cannot arrive without moving"),
            PilotStep::Failed => panic!("a clear flat route failed: {:?}", pilot.error()),
        }
    }
    let first_tick = first_tick.expect("the initial route should eventually produce movement");
    position = simulate(&world, &table, position, &mut velocity, first_tick.input);
    for y in 0..3 {
        world.set(1, y, 0, STONE);
    }

    let mut failed = None;
    for _ in 0..100 {
        match pilot.step(&world, &table, position, true) {
            PilotStep::Move(tick) => {
                position = simulate(&world, &table, position, &mut velocity, tick.input);
            }
            PilotStep::Failed => {
                failed = pilot.error().cloned();
                break;
            }
            PilotStep::Arrived(_) => panic!("the wall must prevent arrival"),
            PilotStep::EdgeDone | PilotStep::Retrying => {}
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
            PilotStep::Move(_) | PilotStep::EdgeDone | PilotStep::Retrying => {}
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
fn pilot_plans_its_first_move_from_the_live_pose_and_velocity() {
    let table = table();
    let world = flat();
    let mut pilot = Pilot::new(PilotConfig::default());
    let goal = Node::new(10, 0, 0);
    pilot.set_goal(goal);

    let position = [0.82, 0.0, 0.18];
    let velocity = [0.25, 0.0, 0.009];
    let mut movement = None;
    for _ in 0..128 {
        match pilot.step_with_velocity(&world, &table, position, velocity, true) {
            PilotStep::Move(tick) => {
                movement = Some(tick);
                break;
            }
            PilotStep::Retrying => {}
            PilotStep::EdgeDone => panic!("the initial edge cannot finish before movement"),
            PilotStep::Arrived(_) => panic!("the distant goal cannot arrive before moving"),
            PilotStep::Failed => panic!("planning failed: {:?}", pilot.error()),
        }
    }
    let movement = movement.expect("the live-pose plan should eventually produce movement");

    // The first A* edge heads for the neighbouring +X cell, not the distant
    // goal: the graph is expanded from the live continuous pose, so the yaw is
    // computed toward that edge's take-off cell. Aiming straight at a goal ten
    // blocks away would be the old single-leap behaviour, not a player walking.
    let dx = 1.5 - position[0];
    let dz = 0.5 - position[2];
    let expected_yaw = (-dx).atan2(dz).to_degrees();
    let centre_yaw = (-1.0_f64).atan2(0.0_f64).to_degrees();
    assert!(
        (movement.input.yaw - expected_yaw).abs() < 1.0e-6,
        "Pilot's first command must aim from the observed continuous position toward its first edge: {} vs {expected_yaw}",
        movement.input.yaw
    );
    assert!(
        (movement.input.yaw - centre_yaw).abs() > 1.0,
        "the yaw must reflect the live offset, not the canonical cell centre"
    );
    // The first expansion heads for a neighbouring cell, so it is a plain
    // walk rather than the old ten-block sprint shortcut. Sprint shortcuts
    // still exist on longer verified spans; this test is about the live pose.
    assert!(
        !movement.input.sprint,
        "the first single-cell expansion is a walk, not a shortcut"
    );
}

#[test]
fn pilot_treats_supported_spawn_as_grounded_after_absolute_position_correction() {
    let table = table();
    let world = flat();
    let mut pilot = Pilot::new(PilotConfig::default());
    let goal = Node::new(10, 0, 0);
    pilot.set_goal(goal);

    // Vanilla's absolute Player Position And Look acknowledgement reports
    // onGround=false. The synced feet are nevertheless exactly on the flat floor.
    let position = [0.5, 0.0, 0.5];
    let mut movement = None;
    for _ in 0..128 {
        match pilot.step_with_velocity(&world, &table, position, [0.0; 3], false) {
            PilotStep::Move(tick) => {
                movement = Some(tick);
                break;
            }
            PilotStep::Retrying => {}
            PilotStep::EdgeDone => panic!("the initial edge cannot finish before movement"),
            PilotStep::Arrived(_) => panic!("the distant goal cannot arrive before moving"),
            PilotStep::Failed => panic!("supported spawn planning failed: {:?}", pilot.error()),
        }
    }
    let movement = movement.expect("the supported spawn should eventually produce movement");

    // The point of this test is the grounded classification after an absolute
    // position correction, not which shortcut the A* cost model prefers. With
    // continuous-state edges the first expansion is a plain walk; demanding a
    // sprint here would only assert an edge-choice detail.
    assert!(
        movement.on_ground,
        "the collision-supported spawn must be treated as grounded, not airborne"
    );
    assert!(
        movement.input.forward > 0.0,
        "the grounded spawn must actually start walking toward the goal"
    );
}

#[test]
fn pilot_requests_neutral_ticks_until_an_airborne_goal_cell_lands() {
    let table = table();
    // The goal is a real standing cell on a raised platform. A flat floor at
    // y=-1 would not support the requested feet cell at y=1.
    let mut world = flat();
    for x in 2..=4 {
        for z in 2..=4 {
            world.set(x, 0, z, STONE);
        }
    }
    let mut pilot = Pilot::new(PilotConfig::default());
    let goal = Node::new(3, 1, 3);
    pilot.set_goal(goal);

    let mut position = [3.5, 1.5, 3.5];
    let mut velocity = [0.0; 3];
    let mut on_ground = false;
    let mut arrived = None;

    // The player enters the target cell while falling. Every Retry must tell
    // the host to submit a neutral movement sample; otherwise the client-side
    // gravity simulation never runs and Vanilla never sends a landing sample.
    for _ in 0..16 {
        match pilot.step_with_velocity(&world, &table, position, velocity, on_ground) {
            PilotStep::Retrying => {
                assert!(
                    pilot.needs_settling_tick(),
                    "a retry inside an airborne goal cell must request a settling sample"
                );
                let tick = mcagent_nav::Physics::new(&world, &table).tick(
                    position,
                    velocity,
                    mcagent_nav::TickInput::default(),
                );
                position = tick.position;
                velocity = tick.velocity;
                on_ground = tick.on_ground;
            }
            PilotStep::Arrived(at) => {
                arrived = Some(at);
                break;
            }
            other => panic!("airborne goal should settle before finishing, got {other:?}"),
        }
    }

    assert_eq!(
        arrived,
        Some(goal),
        "the same waypoint completes after landing"
    );
    assert!(on_ground, "arrival must be backed by the landing sample");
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
