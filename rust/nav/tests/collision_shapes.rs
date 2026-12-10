//! Shape-table tests: the collision geometry of every vanilla block state.
//!
//! These are the tests that would have caught the original one-cube-per-block
//! model. Each one names a real block, asserts the box list the game actually
//! uses, and where it matters asserts the consequence: a slab is walked onto, a
//! fence is thin, a top slab is a ceiling, a stair is climbed in two steps.

use mcagent_nav::blocks::BlockTable;

/// `oak_slab[type=top]` — the first state of the block.
const OAK_SLAB_TOP: i32 = 11_162;
/// `oak_slab[type=bottom]`.
const OAK_SLAB_BOTTOM: i32 = 11_164;
/// `oak_slab[type=double]`.
const OAK_SLAB_DOUBLE: i32 = 11_166;
/// `oak_stairs[facing=east, half=bottom, shape=straight]`.
const OAK_STAIRS_EAST_BOTTOM: i32 = 2_944;
/// `oak_fence[east=false,north=false,south=false,west=false]`.
const OAK_FENCE: i32 = 5_817;
/// `oak_door[facing=east, half=lower, hinge=left, open=false]`.
const OAK_DOOR_CLOSED: i32 = 4_646;
/// `glass_pane[east=false,north=false,south=false,waterlogged=false,west=false]`.
const GLASS_PANE: i32 = 6_779;
/// `white_carpet`.
const WHITE_CARPET: i32 = 10_728;
/// `farmland[moisture=0]`.
const FARMLAND: i32 = 4_286;
/// `snow[layers=4]`.
const SNOW_FOUR: i32 = 5_775;

fn table() -> BlockTable {
    BlockTable::builtin().expect("embedded block table compiles")
}

/// Box list of a state, in 1/32 units, for readable assertions.
fn boxes(table: &BlockTable, state: i32) -> Vec<[i8; 6]> {
    table
        .shape(state)
        .iter()
        .map(|piece| {
            [
                piece.min_x,
                piece.min_y,
                piece.min_z,
                piece.max_x,
                piece.max_y,
                piece.max_z,
            ]
        })
        .collect()
}

#[test]
fn the_table_carries_a_shape_for_every_state() {
    let table = table();
    assert_eq!(table.max_state(), 26_683);
    // 320 distinct shapes and 702 boxes is what the pinned 1.20.5 dump yields for
    // 1.21.1. Pinning the counts means a silent regeneration against different
    // data cannot slip through.
    assert_eq!(table.shape_count(), 320, "distinct collision shapes");
    assert_eq!(table.box_count(), 702, "collision boxes across all shapes");
}

#[test]
fn air_and_liquids_have_no_collision_boxes() {
    let table = table();
    assert!(table.shape(0).is_empty(), "air");
    assert!(table.shape(80).is_empty(), "water");
    assert!(table.shape(96).is_empty(), "lava");
    assert!(table.shape(2_004).is_empty(), "cobweb");
}

#[test]
fn a_full_block_is_one_box_covering_the_cell() {
    let table = table();
    assert_eq!(boxes(&table, 1), vec![[0, 0, 0, 32, 32, 32]], "stone");
    assert!(table.shape(1)[0].is_full_cube());
}

#[test]
fn slabs_are_half_a_block_on_the_side_their_type_says() {
    let table = table();
    assert_eq!(
        boxes(&table, OAK_SLAB_BOTTOM),
        vec![[0, 0, 0, 32, 16, 32]],
        "a bottom slab is the lower half"
    );
    assert_eq!(
        boxes(&table, OAK_SLAB_TOP),
        vec![[0, 16, 0, 32, 32, 32]],
        "a top slab is the upper half"
    );
    assert_eq!(
        boxes(&table, OAK_SLAB_DOUBLE),
        vec![[0, 0, 0, 32, 32, 32]],
        "a double slab is a full block"
    );
}

#[test]
fn a_stair_is_a_half_slab_plus_a_quarter_step() {
    let table = table();
    // facing=east puts the upper step on the +X side.
    assert_eq!(
        boxes(&table, OAK_STAIRS_EAST_BOTTOM),
        vec![[0, 0, 0, 32, 16, 32], [16, 16, 0, 32, 32, 32]],
        "a bottom stair is the lower half plus the upper half on one side"
    );
}

#[test]
fn a_fence_is_three_posts_and_reaches_1_5_blocks() {
    let table = table();
    let shape = boxes(&table, OAK_FENCE);
    assert_eq!(shape.len(), 3, "an unconnected fence is three posts");
    assert!(
        shape.iter().all(|piece| piece[4] == 48),
        "fences are 1.5 blocks tall, which is why boxes must be allowed above 32"
    );
}

#[test]
fn a_closed_door_is_a_thin_panel_and_an_open_one_is_not() {
    let table = table();
    assert_eq!(
        boxes(&table, OAK_DOOR_CLOSED),
        vec![[0, 0, 0, 32, 32, 6]],
        "a closed door is a 3/16 panel on one face"
    );
    // Every door state still collides; the panel only moves around the cell.
    assert!(
        (4_590..4_654).all(|state| !table.shape(state).is_empty()),
        "doors always collide, whatever their hinge or open state"
    );
}

#[test]
fn a_glass_pane_is_a_cross_of_three_boxes() {
    let table = table();
    let shape = boxes(&table, GLASS_PANE);
    assert_eq!(shape.len(), 3, "a pane is a plus sign made of three strips");
    assert!(
        shape.iter().all(|piece| piece[4] == 32),
        "panes are a full block tall"
    );
}

#[test]
fn a_carpet_is_one_sixteenth_and_farmland_is_one_sixteenth_short() {
    let table = table();
    assert_eq!(
        boxes(&table, WHITE_CARPET),
        vec![[0, 0, 0, 32, 2, 32]],
        "a carpet is 1/16 of a block, i.e. 2 units at 1/32"
    );
    assert_eq!(
        boxes(&table, FARMLAND),
        vec![[0, 0, 0, 32, 30, 32]],
        "farmland is 15/16, which is why a player sinks slightly into it"
    );
}

#[test]
fn snow_depth_follows_the_layers_property() {
    let table = table();
    assert_eq!(
        boxes(&table, SNOW_FOUR),
        vec![[0, 0, 0, 32, 12, 32]],
        "four layers is 3/8 of a block"
    );
    // Layer counts are monotonic and start from *no* collision: vanilla's snow
    // layer only collides from two layers up, because one layer is thin enough to
    // walk through. Heights are `(layers - 1) / 8` blocks, i.e. 4 units per layer.
    let mut heights = Vec::new();
    for index in 0..8 {
        let shape = table.shape(5_772 + index);
        heights.push(shape.first().map(|piece| piece.max_y));
    }
    assert_eq!(
        heights,
        vec![
            None,
            Some(4),
            Some(8),
            Some(12),
            Some(16),
            Some(20),
            Some(24),
            Some(28)
        ],
        "snow heights are (layers - 1) / 8, and one layer has no collider at all"
    );
}

#[test]
fn unknown_state_ids_have_no_boxes_instead_of_panicking() {
    let table = table();
    assert!(table.shape(99_999).is_empty());
    assert!(table.shape(-1).is_empty());
}
