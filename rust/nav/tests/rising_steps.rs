//! Diagnostic: can the named-strategy edge table climb a continuous +1 stair?
//!
//! The real Parkour Volcano course reaches its goal through a rising ledge
//! (BFS over the map's real Anvil data finds a 30-cell route with eight +1
//! steps). The live A* frontier exhausts at ~2160 nodes without a route. This
//! narrows the disagreement to one question: does `simulate_move` actually
//! produce a usable edge onto the next +1 cell?

use mcagent_nav::astar::{Navigator, Node};
use mcagent_nav::blocks::BlockTable;
use mcagent_nav::world::GridWorld;

const STONE: i32 = 1;

#[test]
fn named_strategies_climb_a_rising_step_corridor() {
    let table = BlockTable::builtin().expect("embedded block table compiles");
    let mut world = GridWorld::new(-64, 384);
    world.flat(0, STONE);
    let mut feet = 0;
    for x in 2..=12 {
        feet += 1;
        for z in -1..=1 {
            world.set(x, feet - 1, z, STONE);
            for y in feet..feet + 3 {
                world.set(x, y, z, 0);
            }
        }
    }
    let start = Node::new(0, 0, 0);
    let goal = Node::new(12, feet, 0);
    let mut navigator = Navigator::new(&world, &table);
    let result = navigator.find_path(start, goal);
    match &result {
        Ok(path) => println!(
            "climbed: edges={} nodes={} expanded={}",
            path.edges.len(),
            path.nodes.len(),
            path.expanded
        ),
        Err(error) => println!("failed: {error:?}"),
    }
    assert!(result.is_ok(), "named strategies cannot climb +1 steps");
}
