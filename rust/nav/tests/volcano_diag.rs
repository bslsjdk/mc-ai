//! Diagnostic against the real Parkour Volcano geometry.
//!
//! `volcano_fixture.json` is a compact dump of the map's Anvil chunk palette
//! for x=-4..32, z=82..92, y=145..160, encoded as block state ids from the
//! pinned 1.21.1 catalogue. A BFS over the same terrain reaches the goal in
//! 30-34 cells with nine +1 steps, while the live pilot exhausts ~2160 A*
//! nodes. This test asks the question without a server: can the named
//! strategy table find a route over the real geometry at all?

use mcagent_nav::astar::{Navigator, Node};
use mcagent_nav::blocks::BlockTable;
use mcagent_nav::world::GridWorld;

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
    let table = BlockTable::builtin().expect("embedded block table compiles");
    let start = Node::new(-1, 147, 85);
    let goal = Node::new(28, 150, 87);
    let mut navigator = Navigator::new(&world, &table);
    let result = navigator.find_path(start, goal);
    match &result {
        Ok(path) => println!(
            "route: edges={} nodes={} expanded={}",
            path.edges.len(),
            path.nodes.len(),
            path.expanded
        ),
        Err(error) => println!("no route: {error:?}"),
    }
    // Diagnostic only: print the verdict, do not fail CI yet.
    let _ = result;
}
