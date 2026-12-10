//! Path smoothing: the executor must get long, sprinted, physically verified
//! edges on open ground, without inventing shortcuts through walls.

use mcagent_nav::astar::{NavOptions, Navigator, Node};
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
    // A full-height wall across the direct line; the route must go around it.
    world.fill((6, 0, -40), (6, 4, 40), STONE);
    let mut navigator = Navigator::new(&world, &table);
    let path = navigator
        .find_path(Node::new(0, 0, 0), Node::new(12, 0, 0))
        .expect("the finite wall can be walked around");
    for (index, edge) in path.edges.iter().enumerate() {
        let from = path.nodes[index];
        // The wall occupies x=[6, 7), z=[-40, 41). A shortcut may cross
        // the wall's x-plane only outside that z interval; merely crossing x=6
        // is not enough to call it a collision (the route may go around an end).
        let from_x = f64::from(from.x) + 0.5;
        let to_x = f64::from(edge.to.x) + 0.5;
        let wall_plane_x = 6.5;
        let dx = to_x - from_x;
        if dx.abs() > f64::EPSILON
            && (wall_plane_x - from_x) * (wall_plane_x - to_x) <= 0.0
        {
            let t = (wall_plane_x - from_x) / dx;
            let crossing_z =
                f64::from(from.z) + 0.5 + t * f64::from(edge.to.z - from.z);
            assert!(
                crossing_z < -40.0 || crossing_z > 41.0,
                "edge {index} crosses the wall at z={crossing_z}: {from:?} -> {:?}",
                edge.to
            );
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
    let remaining = (position[0] - 10.5).hypot(position[2] - 0.5);
    assert!(
        remaining <= 0.30 + 1.0e-6,
        "replay did not arrive inside the shortcut radius: {position:?}"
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
        let rad = edge.yaw.to_radians();
        let facing = (-rad.sin(), rad.cos());
        let length = (dx * dx + dz * dz).sqrt();
        if length < 1e-9 {
            continue;
        }
        let dot = (facing.0 * dx + facing.1 * dz) / length;
        assert!(
            dot > 0.9,
            "edge {index} yaw {} does not point from {from:?} to {:?} (dot {dot})",
            edge.yaw,
            edge.to
        );
    }
}
