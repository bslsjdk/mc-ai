//! A* over *simulated* vanilla moves.
//!
//! The usual failure of Minecraft pathfinders is that the graph encodes the
//! author's belief about movement ("a jump clears three blocks") instead of the
//! game's actual behaviour. Every edge here is produced by running the real
//! physics from [`crate::physics`] and reading off the block the player ends up
//! standing on. If the simulation cannot land the player somewhere legal, the
//! edge does not exist — including edges a naive planner would happily draw
//! through a wall, off a cliff into unloaded chunks, or across a gap too wide to
//! clear.
//!
//! Costs are in ticks, because that is what the executor pays: one tick is 50 ms
//! at 20 tps, and the tick count of an edge is measured, not estimated.
//!
//! Two edge families are generated per direction:
//!
//! * **walk** — hold forward; the edge ends on the first *different* standable
//!   block. One tick of forward travel is ~0.02 blocks and a walk settles at
//!   0.22, so this is normally a one-block step, including a 0.6 step-up.
//! * **jump** — hold forward and jump. A standstill jump is deliberately
//!   simulated with zero run-up, so it crosses one gap; the sprint variant takes
//!   a short run-up and can clear wider ones. The landing block decides where the
//!   edge goes, which is why a jump edge is allowed to span several blocks.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

use crate::blocks::BlockTable;
use crate::physics::{Physics, TickInput};
use crate::world::BlockView;

/// A standing position: block coordinates of the player's feet.
///
/// The player is 1.8 tall, so a node is only valid when both `y` and `y + 1` are
/// free. A one-block gap is never a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Node {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Node {
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// Centre of the feet block on the horizontal plane.
    ///
    /// The height is **not** included: the feet of a player standing on a slab
    /// are half a block above `y`, and on a fence half a block above `y + 1`. Only
    /// the shape table knows, so callers use
    /// [`Navigator::feet_position`](crate::astar::Navigator::feet_position).
    pub fn block_center(self) -> (f64, f64) {
        (f64::from(self.x) + 0.5, f64::from(self.z) + 0.5)
    }

    pub fn distance_to(self, other: Self) -> f64 {
        let dx = f64::from(self.x - other.x);
        let dy = f64::from(self.y - other.y);
        let dz = f64::from(self.z - other.z);
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    /// Chebyshev distance on the horizontal plane, as blocks.
    pub fn horizontal_gap(self, other: Self) -> i32 {
        (self.x - other.x).abs().max((self.z - other.z).abs())
    }
}

/// How a single edge is walked, so an executor can replay it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    pub to: Node,
    /// Yaw in degrees, in Minecraft's convention (0 = +Z, grows toward -X).
    pub yaw: f64,
    pub jump: bool,
    pub sprint: bool,
    /// Measured duration of the move in ticks.
    pub ticks: u32,
    /// True when the move left the ground (a jump or a drop).
    pub airborne: bool,
}

/// A planned route.
#[derive(Debug, Clone, Default)]
pub struct Path {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Total measured ticks; the executor's time budget.
    pub ticks: u32,
    /// Nodes expanded, for diagnosing a slow plan.
    pub expanded: usize,
}

impl Path {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn start(&self) -> Option<Node> {
        self.nodes.first().copied()
    }

    pub fn goal(&self) -> Option<Node> {
        self.nodes.last().copied()
    }

    /// Straight-line length of the route in blocks, ignoring vertical drops.
    pub fn horizontal_length(&self) -> f64 {
        self.nodes
            .windows(2)
            .map(|pair| {
                let dx = f64::from(pair[1].x - pair[0].x);
                let dz = f64::from(pair[1].z - pair[0].z);
                (dx * dx + dz * dz).sqrt()
            })
            .sum()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathError {
    /// The start block is not a legal standing position.
    StartNotStanding(Node),
    /// The goal block is not a legal standing position.
    GoalNotStanding(Node),
    /// No route exists within the search budget.
    NoPath { expanded: usize, budget: usize },
}

impl std::fmt::Display for PathError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StartNotStanding(node) => write!(
                formatter,
                "start ({}, {}, {}) is not a standing position",
                node.x, node.y, node.z
            ),
            Self::GoalNotStanding(node) => write!(
                formatter,
                "goal ({}, {}, {}) is not a standing position",
                node.x, node.y, node.z
            ),
            Self::NoPath { expanded, budget } => {
                write!(
                    formatter,
                    "no path found after {expanded} of {budget} nodes"
                )
            }
        }
    }
}

impl std::error::Error for PathError {}

/// Tunables. Defaults are deliberately conservative: a slower path that exists
/// beats a fast one that walks into lava.
#[derive(Debug, Clone)]
pub struct NavOptions {
    /// Hard cap on expanded nodes.
    pub node_budget: usize,
    /// Accept any node within this distance of the goal. Zero means exact.
    pub goal_tolerance: f64,
    /// Longest single edge, in ticks.
    pub max_edge_ticks: u32,
    /// Longest single edge that starts or ends in liquid, in ticks.
    ///
    /// Crossing water is not one move: the player walks in, sinks, swims across
    /// holding jump, and climbs the far bank. Forty ticks is enough for a walk
    /// and a jump but not for that, so water gets its own, larger budget.
    pub max_water_edge_ticks: u32,
    /// Extra ticks charged for ending an edge in water.
    pub water_penalty: u32,
    /// Extra ticks charged for a hazard block.
    pub hazard_penalty: u32,
    /// Extra ticks charged per block of fall distance.
    pub fall_penalty_per_block: u32,
    /// Refuse edges that land on or next to a hazard.
    pub forbid_hazard: bool,
    /// Refuse edges that pass through water.
    pub forbid_water: bool,
    /// Refuse any drop deeper than this.
    pub max_fall: i32,
}

impl Default for NavOptions {
    fn default() -> Self {
        Self {
            node_budget: 40_000,
            goal_tolerance: 0.0,
            max_edge_ticks: 40,
            max_water_edge_ticks: 120,
            water_penalty: 24,
            hazard_penalty: 400,
            fall_penalty_per_block: 3,
            forbid_hazard: true,
            forbid_water: false,
            max_fall: 3,
        }
    }
}

/// A* search over a [`BlockView`] using simulated moves.
pub struct Navigator<'a, V: BlockView + ?Sized> {
    view: &'a V,
    table: &'a BlockTable,
    physics: Physics<'a, V>,
    options: NavOptions,
    standing_cache: HashMap<Node, bool>,
    move_cache: HashMap<(Node, u8, u8), Option<Edge>>,
}

const DIRECTIONS: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strategy {
    /// Hold forward until standing on a different block.
    Walk,
    /// Standstill jump, zero run-up: crosses one gap.
    Jump,
    /// Short run-up then jump: crosses wider gaps.
    SprintJump,
}

impl Strategy {
    const fn index(self) -> u8 {
        match self {
            Self::Walk => 0,
            Self::Jump => 1,
            Self::SprintJump => 2,
        }
    }

    /// Ticks of forward travel before the jump is pressed.
    const fn run_up(self) -> u32 {
        match self {
            Self::Walk => 0,
            Self::Jump => 0,
            Self::SprintJump => 4,
        }
    }

    const fn jumps(self) -> bool {
        !matches!(self, Self::Walk)
    }
}

const STRATEGIES: [Strategy; 3] = [Strategy::Walk, Strategy::Jump, Strategy::SprintJump];

impl<'a, V: BlockView + ?Sized> Navigator<'a, V> {
    pub fn new(view: &'a V, table: &'a BlockTable) -> Self {
        Self::with_options(view, table, NavOptions::default())
    }

    pub fn with_options(view: &'a V, table: &'a BlockTable, options: NavOptions) -> Self {
        Self {
            view,
            table,
            physics: Physics::new(view, table),
            options,
            standing_cache: HashMap::new(),
            move_cache: HashMap::new(),
        }
    }

    pub fn options(&self) -> &NavOptions {
        &self.options
    }

    /// True when the player box standing in this node overlaps no geometry.
    ///
    /// The feet height is read from the shape table, so a node whose floor is a
    /// slab is tested with the body half a block up, where it actually is.
    pub fn is_clear(&self, node: Node) -> bool {
        self.physics.free(self.start_position(node))
    }

    /// Feet position for a node, or `None` when the node has no floor.
    ///
    /// `None` is the honest answer for a liquid cell: a swimmer has no surface to
    /// stand on, they float at whatever height buoyancy puts them at. Use
    /// [`Self::start_position`] when a position is needed regardless.
    pub fn feet_position(&self, node: Node) -> Option<[f64; 3]> {
        self.physics.feet_position(node.x, node.y, node.z)
    }

    /// Where a simulation of this node starts.
    ///
    /// On solid ground this is the shape-derived feet height. In liquid it is the
    /// bottom of the cell, because a swimmer's height is not a property of the
    /// block: the physics settles them onto the surface on the first tick.
    pub fn start_position(&self, node: Node) -> [f64; 3] {
        self.feet_position(node).unwrap_or([
            f64::from(node.x) + 0.5,
            f64::from(node.y),
            f64::from(node.z) + 0.5,
        ])
    }

    /// True when the player can stand here: both body blocks free, something
    /// solid underneath, and the terrain actually loaded.
    pub fn is_standable(&mut self, node: Node) -> bool {
        if let Some(cached) = self.standing_cache.get(&node) {
            return *cached;
        }
        let result = self.compute_standable(node);
        self.standing_cache.insert(node, result);
        result
    }

    fn compute_standable(&self, node: Node) -> bool {
        // Everything the question needs is shape-aware and lives in `Physics`:
        // is there a surface under the footprint inside this cell, is the body
        // free once the feet are on it, and is the head cell loaded and safe.
        //
        // Unloaded terrain is never standable: the server has not said what is
        // there, so assuming air would route the bot into the void. A liquid cell
        // is standable without a floor, because a swimmer holds a height at the
        // surface; without that rule a channel is uncrossable, since every
        // intermediate swim position has nothing solid underneath.
        self.physics.standable(node.x, node.y, node.z)
    }

    /// Nearest standable node to `target`, searched outward within `radius`.
    ///
    /// Callers routinely hand over a goal that is one block off — the block they
    /// want to stand *on* rather than *in*, which is one above the legal spot. So
    /// the search goes downward as well as upward, with vertical distance
    /// weighted double: a snap should prefer the same column over a spot on a
    /// different floor. The result is returned rather than assumed, so the caller
    /// can see where it actually landed.
    pub fn snap_to_standing(&mut self, target: Node, radius: i32) -> Option<Node> {
        if self.is_standable(target) {
            return Some(target);
        }
        let mut best: Option<(i32, Node)> = None;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    let candidate = Node::new(target.x + dx, target.y + dy, target.z + dz);
                    let cost = dx.abs() + dz.abs() + dy.abs() * 2;
                    if cost > radius {
                        continue;
                    }
                    if !self.is_standable(candidate) {
                        continue;
                    }
                    match best {
                        Some((best_cost, _)) if best_cost <= cost => {}
                        _ => best = Some((cost, candidate)),
                    }
                }
            }
        }
        best.map(|(_, node)| node)
    }

    /// Plan a route. `start` should be the player's current standing node.
    pub fn find_path(&mut self, start: Node, goal: Node) -> Result<Path, PathError> {
        let mut start = start;
        if !self.is_standable(start) {
            // A player can legitimately be mid-air (falling). Settle first and
            // plan from wherever they come to rest. `settle` needs `&mut self` on
            // the physics, so it runs before any `&mut self` navigator borrow.
            let from = self.start_position(start);
            let (settled, _) = {
                let physics = &mut self.physics;
                physics.settle(from, 40)
            };
            // `floor`, not `round`: the feet of a player on a slab are at y+0.5
            // and rounding that would invent the node above the slab.
            let node = Node::new(
                settled[0].floor() as i32,
                settled[1].floor() as i32,
                settled[2].floor() as i32,
            );
            if self.is_standable(node) {
                start = node;
            } else {
                return Err(PathError::StartNotStanding(start));
            }
        }
        if !self.is_standable(goal) {
            return Err(PathError::GoalNotStanding(goal));
        }
        self.search(start, goal)
    }

    fn search(&mut self, start: Node, goal: Node) -> Result<Path, PathError> {
        let tolerance = self.options.goal_tolerance;
        let reached = |node: Node| {
            if tolerance > 0.0 {
                node.distance_to(goal) <= tolerance
            } else {
                node == goal
            }
        };

        if reached(start) {
            return Ok(Path {
                nodes: vec![start],
                edges: Vec::new(),
                ticks: 0,
                expanded: 1,
            });
        }

        let mut open: BinaryHeap<OpenEntry> = BinaryHeap::new();
        let mut cost_so_far: HashMap<Node, u32> = HashMap::new();
        let mut came_from: HashMap<Node, (Node, Edge)> = HashMap::new();
        let mut expanded = 0usize;

        cost_so_far.insert(start, 0);
        open.push(OpenEntry {
            estimated_total: self.heuristic(start, goal),
            cost: 0,
            node: start,
        });

        while let Some(entry) = open.pop() {
            let node = entry.node;
            if entry.cost > *cost_so_far.get(&node).unwrap_or(&u32::MAX) {
                continue;
            }
            if reached(node) {
                return Ok(self.reconstruct(&came_from, start, node, entry.cost, expanded));
            }
            expanded += 1;
            if expanded > self.options.node_budget {
                return Err(PathError::NoPath {
                    expanded,
                    budget: self.options.node_budget,
                });
            }

            for edge in self.edges_from(node) {
                let next_cost = entry.cost.saturating_add(edge.ticks);
                let better = match cost_so_far.get(&edge.to) {
                    Some(existing) => next_cost < *existing,
                    None => true,
                };
                if !better {
                    continue;
                }
                cost_so_far.insert(edge.to, next_cost);
                came_from.insert(edge.to, (node, edge));
                open.push(OpenEntry {
                    estimated_total: next_cost.saturating_add(self.heuristic(edge.to, goal)),
                    cost: next_cost,
                    node: edge.to,
                });
            }
        }

        Err(PathError::NoPath {
            expanded,
            budget: self.options.node_budget,
        })
    }

    fn reconstruct(
        &self,
        came_from: &HashMap<Node, (Node, Edge)>,
        start: Node,
        goal: Node,
        ticks: u32,
        expanded: usize,
    ) -> Path {
        let mut nodes = vec![goal];
        let mut edges = Vec::new();
        let mut cursor = goal;
        while cursor != start {
            let Some((previous, edge)) = came_from.get(&cursor) else {
                break;
            };
            edges.push(*edge);
            nodes.push(*previous);
            cursor = *previous;
        }
        nodes.reverse();
        edges.reverse();
        Path {
            nodes,
            edges,
            ticks,
            expanded,
        }
    }

    /// Admissible estimate in ticks. The fastest vanilla horizontal travel is a
    /// sprint at 0.286 blocks/tick, i.e. 3.50 ticks per block, so this never
    /// overestimates.
    fn heuristic(&self, from: Node, to: Node) -> u32 {
        (from.distance_to(to) * 3.5) as u32
    }

    fn edges_from(&mut self, node: Node) -> Vec<Edge> {
        let mut edges = Vec::new();
        for (direction_index, direction) in DIRECTIONS.iter().enumerate() {
            let diagonal = direction.0 != 0 && direction.1 != 0;
            // Diagonals only walk: a diagonal jump needs a 45-degree take-off the
            // executor cannot reproduce reliably, and faking the edge is exactly
            // the failure mode this module exists to avoid.
            let strategies: &[Strategy] = if diagonal {
                &STRATEGIES[..1]
            } else {
                &STRATEGIES[..]
            };
            for strategy in strategies {
                let key = (node, direction_index as u8, strategy.index());
                let resolved = match self.move_cache.get(&key).copied() {
                    Some(value) => value,
                    None => {
                        let value = self.simulate_move(node, *direction, *strategy);
                        self.move_cache.insert(key, value);
                        value
                    }
                };
                if let Some(edge) = resolved {
                    edges.push(edge);
                }
            }
        }
        edges
    }

    /// Run the physics and read off where the player ends up standing.
    fn simulate_move(
        &mut self,
        from: Node,
        direction: (i32, i32),
        strategy: Strategy,
    ) -> Option<Edge> {
        let start = self.start_position(from);
        if !self.physics.free(start) {
            return None;
        }
        let yaw = yaw_towards(direction);
        // A move that touches liquid needs room to sink, swim and climb out;
        // a dry move is a walk or a jump and is bounded much tighter.
        let starts_wet = self.physics.in_liquid(start);
        let max_ticks = if starts_wet {
            self.options.max_water_edge_ticks
        } else {
            self.options.max_edge_ticks
        };

        let mut position = start;
        let mut velocity = [0.0, 0.0, 0.0];
        let mut on_ground = true;
        let mut ticks = 0u32;
        let mut in_water = false;
        let mut saw_air = false;
        let mut jumped = false;
        let run_up = strategy.run_up();

        while ticks < max_ticks {
            // Jump is "held", not tapped: on the ground that starts one jump, and
            // in liquid it swims upward for as long as it is held. A single-tick
            // press cannot lift a sinking box out of a channel, which is why the
            // water edge existed but was unreachable.
            let in_liquid_now = self.physics.in_liquid(position);
            let press = if in_liquid_now {
                strategy.jumps() || strategy == Strategy::Walk
            } else {
                strategy.jumps() && !jumped && ticks >= run_up
            };
            if press && !in_liquid_now {
                jumped = true;
            }
            let input = TickInput {
                forward: 1.0,
                strafe: 0.0,
                yaw,
                jump: press,
                sneak: false,
                sprint: matches!(strategy, Strategy::SprintJump),
                flying: false,
            };
            let tick = self.physics.tick(position, velocity, input);
            position = tick.position;
            velocity = tick.velocity;
            on_ground = tick.on_ground;
            in_water |= tick.in_liquid;
            if !on_ground {
                saw_air = true;
            }
            ticks += 1;

            if on_ground {
                let landed = node_at(position);
                if landed != from {
                    // A jump strategy must actually have left the ground;
                    // otherwise it is just a walk and the walk edge already
                    // covers it, at a lower cost.
                    if strategy.jumps() && !saw_air {
                        return None;
                    }
                    break;
                }
                // Walking on the spot: the move is blocked.
                if ticks >= 4 && !strategy.jumps() {
                    return None;
                }
            }
            // A water move is deliberately *not* cut short at the first block
            // boundary. Crossing a channel is one action -- walk in, sink, swim
            // holding jump, climb the far bank -- and breaking it into
            // block-by-block edges produces intermediate nodes floating mid-water
            // that nothing else can reach. The loop runs until the player is back
            // on solid ground or the water budget runs out, which is also what
            // `water_diagnostics` measures directly.
        }

        // Let gravity finish so the landing block is authoritative.
        let mut settle = 0;
        while !on_ground && settle < 24 {
            let tick = self.physics.tick(
                position,
                velocity,
                TickInput {
                    yaw,
                    ..TickInput::default()
                },
            );
            position = tick.position;
            velocity = tick.velocity;
            on_ground = tick.on_ground;
            in_water |= tick.in_liquid;
            ticks += 1;
            settle += 1;
        }
        if !on_ground && !in_water {
            // Still falling at the end of the simulation: not a usable edge. A
            // floating player is not falling, which is why liquid is exempt.
            return None;
        }

        let landed = node_at(position);
        if landed == from {
            return None;
        }
        // Refuse teleport-looking edges: a move cannot cross more than this. A
        // water move gets a wider window because swimming is genuinely faster than
        // walking over the same distance and the surface bobs vertically.
        let gap_limit = if in_water { 8 } else { 4 };
        if landed.horizontal_gap(from) > gap_limit || (from.y - landed.y).abs() > 4 {
            return None;
        }
        // A player who ends the move floating in liquid is standing in the only
        // sense that matters for navigation: they hold a height and can move on.
        // `is_standable` already accepts a liquid surface block.
        if !self.is_standable(landed) {
            return None;
        }
        if in_water && self.options.forbid_water {
            return None;
        }

        // A fall limit is about landing safely. Water is the one thing that makes a
        // long drop survivable, so it is exempt: a player who drops into a channel
        // has not fallen to their death.
        let drop = from.y - landed.y;
        if drop > self.options.max_fall && !in_water {
            return None;
        }
        let hazard = self.touches_hazard(landed);
        if hazard && self.options.forbid_hazard {
            return None;
        }

        let mut cost = ticks;
        if in_water {
            cost = cost.saturating_add(self.options.water_penalty);
        }
        if drop > 0 {
            cost = cost.saturating_add(
                self.options
                    .fall_penalty_per_block
                    .saturating_mul(drop as u32),
            );
        }
        if hazard {
            cost = cost.saturating_add(self.options.hazard_penalty);
        }

        Some(Edge {
            to: landed,
            yaw,
            jump: jumped,
            sprint: matches!(strategy, Strategy::SprintJump),
            ticks: cost,
            airborne: saw_air,
        })
    }

    fn touches_hazard(&self, node: Node) -> bool {
        let probe = |x: i32, y: i32, z: i32| match self.view.block_state(x, y, z) {
            Some(state) => self.table.info(state).is_hazard(),
            None => false,
        };
        probe(node.x, node.y, node.z)
            || probe(node.x, node.y + 1, node.z)
            || probe(node.x, node.y - 1, node.z)
    }
}

/// The block the player's feet are *in*.
///
/// `floor`, not `round`: a swimming player floats with their feet around y=0.75,
/// and rounding that to 1 invents a node one block above the water surface which
/// no edge can ever reach. Flooring keeps a floating player on the surface block,
/// which is where they actually are.
fn node_at(position: [f64; 3]) -> Node {
    Node::new(
        position[0].floor() as i32,
        position[1].floor() as i32,
        position[2].floor() as i32,
    )
}

fn yaw_towards(direction: (i32, i32)) -> f64 {
    let dx = f64::from(direction.0);
    let dz = f64::from(direction.1);
    // Facing is (-sin(yaw), cos(yaw)), so sin = -dx and cos = dz.
    (-dx).atan2(dz).to_degrees()
}

/// `BinaryHeap` is a max-heap; reverse the comparison so the lowest estimate wins.
struct OpenEntry {
    estimated_total: u32,
    cost: u32,
    node: Node,
}

impl PartialEq for OpenEntry {
    fn eq(&self, other: &Self) -> bool {
        self.estimated_total == other.estimated_total && self.node == other.node
    }
}

impl Eq for OpenEntry {}

impl Ord for OpenEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .estimated_total
            .cmp(&self.estimated_total)
            .then_with(|| other.cost.cmp(&self.cost))
            .then_with(|| other.node.cmp(&self.node))
    }
}

impl PartialOrd for OpenEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
