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
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::time::{Duration, Instant};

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
    /// **Cost** of the move in ticks, penalties included.
    ///
    /// This is what A* compares, and it is deliberately not the duration: water
    /// costs 24 extra ticks and a hazard costs 400, because a route through them
    /// is worse than a longer dry one. An executor must not use this as a tick
    /// budget — see [`Self::duration`].
    pub ticks: u32,
    /// **Measured duration** of the move in ticks, with no penalties.
    ///
    /// This is how many ticks the simulation actually took, so it is the only
    /// correct budget for replaying the edge. The two were the same field until an
    /// executor was written; a water edge then looked 24 ticks longer than it is,
    /// and a hazard edge 400 ticks longer.
    pub duration: u32,
    /// True when the move left the ground (a jump or a drop).
    pub airborne: bool,
    /// True when this edge came from the exact jump search rather than from a
    /// named strategy.
    ///
    /// The input sequence itself lives in [`Path::exact_inputs`], keyed by edge
    /// index, because `Edge` is `Copy` and a `Vec` would end that. An exact edge
    /// must be replayed verbatim: it was found by searching, so no strategy can
    /// reconstruct it.
    pub exact: bool,
    /// Mid-air yaw offset in degrees, added to `yaw` once airborne.
    ///
    /// Stored rather than inferred because the executor cannot recover it from
    /// the endpoints: two jumps with the same start and end can differ in the
    /// curve that got them there, and replaying the wrong one lands short.
    pub air_turn: f64,
}

impl Edge {
    /// The yaw held after take-off, or `None` when the jump is straight.
    pub fn turned_yaw(self) -> Option<f64> {
        if self.air_turn == 0.0 {
            None
        } else {
            Some(self.yaw + self.air_turn)
        }
    }

    /// The input sequence that reproduces this edge.
    ///
    /// Reconstructed from the flags rather than stored, so a planner and an
    /// executor cannot disagree about what a jump edge means. `sprint` is only
    /// ever set together with `jump` (see the strategy table), which is what makes
    /// the mapping exact: walk, jump, sprint-jump.
    pub fn plan(self) -> MovePlan {
        if !self.jump {
            MovePlan {
                yaw: self.yaw,
                // A level shortcut edge sprints without jumping, so the sprint
                // flag must survive the walk branch. Plain walk edges still carry
                // sprint=false and are unchanged.
                sprint: self.sprint,
                jumps: false,
                run_up: 0,
                air_yaw: None,
            }
        } else if self.sprint {
            MovePlan {
                yaw: self.yaw,
                sprint: true,
                jumps: true,
                run_up: SPRINT_RUN_UP,
                air_yaw: self.turned_yaw(),
            }
        } else {
            MovePlan {
                yaw: self.yaw,
                sprint: false,
                jumps: true,
                run_up: 0,
                air_yaw: self.turned_yaw(),
            }
        }
    }
}

/// The per-tick input sequence of one edge.
///
/// One definition, used by both [`Navigator::simulate_move`] and
/// [`crate::exec::Executor`]. This is not tidiness: the entire premise of the
/// crate is that the planner's belief and the executor's behaviour are the same
/// thing. Two copies of "when do I press jump" would drift, and the drift would
/// only show up as a bot that walks into a wall on a route it planned itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovePlan {
    pub yaw: f64,
    pub sprint: bool,
    /// True for a jump or sprint-jump edge; false for a plain walk.
    pub jumps: bool,
    /// Ticks of forward travel before the jump is pressed.
    pub run_up: u32,
    /// Yaw to hold once the jump has left the ground, if it differs from `yaw`.
    ///
    /// This is air steering: a player can change yaw in mid-air and the air
    /// acceleration follows the new facing, which is how a jump that starts
    /// straight can curve onto a platform the straight line would miss. `None`
    /// keeps one yaw for the whole move.
    pub air_yaw: Option<f64>,
}

/// Forward ticks before the jump in a sprint-jump: enough to reach sprint speed.
pub const SPRINT_RUN_UP: u32 = 4;

impl MovePlan {
    /// Input for one tick of this move.
    ///
    /// `jumped` is the "already left the ground on purpose" latch. In liquid the
    /// jump key is held instead, because one tick of `+0.06` cannot lift a sinking
    /// box out of a channel — and a walk edge also holds it, so that entering
    /// water while walking still swims rather than sinking.
    pub fn input(&self, tick: u32, jumped: &mut bool, in_liquid: bool) -> TickInput {
        self.input_with_air(tick, jumped, in_liquid, false)
    }

    /// Same as [`Self::input`], but applies `air_yaw` once airborne.
    ///
    /// Split out rather than folded into `input` so the existing callers keep
    /// their exact behaviour: an air-steered edge must be replayed by the
    /// executor with the same switch, or the replay diverges from the plan.
    pub fn input_with_air(
        &self,
        tick: u32,
        jumped: &mut bool,
        in_liquid: bool,
        airborne: bool,
    ) -> TickInput {
        // In liquid the jump key is *held* for every move, including a plain walk.
        // One tick of `+0.06` cannot lift a sinking box, so a walk that enters
        // water and then stops pressing would sink to the bottom of the channel
        // instead of swimming out. On land, a jump is a single press after the
        // run-up: pressing again would be a second jump on landing.
        let press = if in_liquid {
            true
        } else {
            self.jumps && !*jumped && tick >= self.run_up
        };
        if press && !in_liquid {
            *jumped = true;
        }
        let yaw = if airborne {
            self.air_yaw.unwrap_or(self.yaw)
        } else {
            self.yaw
        };
        TickInput {
            forward: 1.0,
            strafe: 0.0,
            yaw,
            jump: press,
            sneak: false,
            sprint: self.sprint,
            flying: false,
        }
    }
}

/// A planned route.
#[derive(Debug, Clone, Default)]
pub struct Path {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Concrete input sequences for edges whose `exact` flag is set, keyed by
    /// edge index. Kept beside the edges instead of inside them so `Edge` stays
    /// `Copy`, which the whole planner relies on.
    pub exact_inputs: HashMap<usize, Vec<crate::jump::InputTick>>,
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

    /// The part of this route that starts at `node`.
    ///
    /// Used when a verified prefix has already been walked and the rest of the
    /// planned route is still valid: the executor continues with the remaining
    /// edges instead of the search being thrown away and redone.
    pub fn suffix_from(&self, node: Node) -> Option<Path> {
        let index = self.nodes.iter().position(|candidate| *candidate == node)?;
        if index == 0 || index >= self.edges.len() {
            return None;
        }
        let mut exact_inputs = HashMap::new();
        for (edge_index, inputs) in &self.exact_inputs {
            if *edge_index >= index {
                exact_inputs.insert(edge_index - index, inputs.clone());
            }
        }
        let ticks = self.edges[index..].iter().map(|edge| edge.ticks).sum();
        Some(Path {
            nodes: self.nodes[index..].to_vec(),
            edges: self.edges[index..].to_vec(),
            exact_inputs,
            ticks,
            expanded: self.expanded,
        })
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
    /// The wall-clock budget ran out before the search finished. This is *not* a
    /// proof that no route exists: the same query may succeed with more time.
    TimedOut { expanded: usize, elapsed_ms: u128 },
    /// The open heap emptied while the search was still fenced in by terrain
    /// the client never received. Distinct from `NoPath`: the reachable
    /// component was delimited by missing chunks, not by physics.
    UnloadedBoundary {
        expanded: usize,
        boundary: usize,
        wait_slices: u32,
        reopens: u32,
        sample: Vec<Node>,
    },
    /// A live persistent search exhausted its open heap on fully loaded
    /// terrain. `nearest` is the closest cell the movement graph could reach,
    /// so a caller can see exactly which jump the strategy table missed.
    FrontierExhausted {
        expanded: usize,
        budget: usize,
        nearest: Node,
        distance_sq: u64,
        rescues: u32,
    },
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
            Self::TimedOut {
                expanded,
                elapsed_ms,
            } => write!(
                formatter,
                "search timed out after {elapsed_ms} ms and {expanded} nodes; \
                 no conclusion about reachability"
            ),
            Self::UnloadedBoundary {
                expanded,
                boundary,
                wait_slices,
                reopens,
                sample,
            } => {
                let shown: Vec<String> = sample
                    .iter()
                    .take(6)
                    .map(|node| format!("({},{},{})", node.x, node.y, node.z))
                    .collect();
                write!(
                    formatter,
                    "frontier fenced by unloaded terrain after {expanded} nodes: \
                     {boundary} boundary cells, {wait_slices} wait slices, \
                     {reopens} reopens, sample {}",
                    shown.join(" ")
                )
            }
            Self::FrontierExhausted {
                expanded,
                budget,
                nearest,
                distance_sq,
                rescues,
            } => write!(
                formatter,
                "frontier exhausted after {expanded} of {budget} nodes and \
                 {rescues} exact-input rescue rounds; \
                 closest reachable cell ({},{},{}) is {:.2} blocks from the goal",
                nearest.x,
                nearest.y,
                nearest.z,
                (*distance_sq as f64).sqrt()
            ),
        }
    }
}

impl std::error::Error for PathError {}

/// Persistent A* frontier. It owns no world borrow, so a caller can advance
/// bounded work each client tick while the live world continues to update.
pub struct PathSearch {
    start: Node,
    goal: Node,
    tolerance: f64,
    budget: usize,
    open: BinaryHeap<OpenEntry>,
    cost_so_far: HashMap<Node, u32>,
    came_from: HashMap<Node, (Node, Edge, Option<Vec<crate::jump::InputTick>>)>,
    goals: Option<HashSet<Node>>,
    goal_bounds: Option<(i32, i32, i32, i32)>,
    initial: Option<MovementState>,
    expanded: usize,
    completed: Option<Path>,
    /// Frontier nodes whose expansion ran into terrain the client has not
    /// received yet. While the open heap is empty but this is not, the search
    /// is waiting for chunks rather than reporting NoPath.
    unloaded_boundary: Vec<Node>,
    /// Block cells that answered `None` during expansion, re-probed each slice
    /// so the search notices when the server streams the missing chunks.
    unloaded_probes: Vec<(i32, i32, i32)>,
    /// Times the frontier was re-opened after missing chunks arrived. Bounded
    /// so a permanently unloaded neighbour cannot spin forever.
    reopens: u32,
    /// Slices spent with an empty heap waiting for chunks. Bounded so a
    /// neighbour that never loads (world border, another dimension) ends as a
    /// reported failure instead of an endless Pending.
    wait_slices: u32,
    /// Nodes selected for an exact-input rescue after the named strategies
    /// exhausted the graph, with the candidate index to resume from. One is
    /// handled per slice, so an interrupted search continues instead of
    /// replaying its first candidate forever.
    rescue_pending: Vec<(Node, usize)>,
    /// Nodes already searched this way, so a round cannot repeat work.
    rescued: HashSet<Node>,
    /// Completed rescue rounds.
    rescues: u32,
    /// Memoised exact-jump searches. `Navigator` is rebuilt every client tick,
    /// so a cache that lives on it makes a sliced rescue recompute the same
    /// beam search forever. The frontier outlives the navigator, so the cache
    /// belongs here.
    jump_cache: crate::jump::JumpCache,
}

impl PathSearch {
    pub fn expanded(&self) -> usize {
        self.expanded
    }

    /// Exact-input searches memoised so far. During a frontier rescue this is
    /// the only work counter that grows: no A* node is expanded while the
    /// beam search probes candidate jumps. A stall guard that only watches
    /// `expanded` would kill a healthy rescue.
    pub fn jump_cache_len(&self) -> usize {
        self.jump_cache.len()
    }

    pub fn start(&self) -> Node {
        self.start
    }

    pub fn goal(&self) -> Node {
        self.goal
    }

    pub fn initial_state(&self) -> Option<MovementState> {
        self.initial
    }

    /// True while the only thing missing is terrain: the open heap is empty but
    /// the frontier touched cells the client has not received yet. The search
    /// keeps its costs and parent links and resumes from that breakpoint.
    pub fn is_waiting_for_world(&self) -> bool {
        self.open.is_empty()
            && !self.unloaded_boundary.is_empty()
            && self.reopens < MAX_WORLD_REOPENS
    }

    /// Continue a pending search from a node the caller has already reached.
    ///
    /// A tick loop walks the verified prefix while the frontier is still being
    /// expanded. When the prefix ends, the search is re-rooted at the node the
    /// player actually stands on instead of being restarted: costs, parent
    /// links, the open heap and the missing-terrain boundary all survive, so
    /// the next slice expands from the breakpoint. Nodes whose parent chain
    /// does not pass through `node` are dropped, because their route is no
    /// longer rooted at the player.
    pub fn reroot(&mut self, node: Node) -> bool {
        if self.completed.is_some() {
            return false;
        }
        let Some(&node_cost) = self.cost_so_far.get(&node) else {
            return false;
        };
        if node == self.start {
            return true;
        }
        let mut verdicts: HashMap<Node, bool> = HashMap::new();
        verdicts.insert(node, true);
        let nodes: Vec<Node> = self.cost_so_far.keys().copied().collect();
        let mut keep: HashSet<Node> = HashSet::new();
        for candidate in nodes {
            if self.reaches(candidate, node, &mut verdicts) {
                keep.insert(candidate);
            }
        }
        keep.insert(node);
        self.cost_so_far.retain(|key, _| keep.contains(key));
        for value in self.cost_so_far.values_mut() {
            *value = value.saturating_sub(node_cost);
        }
        self.cost_so_far.insert(node, 0);
        self.came_from
            .retain(|target, _| keep.contains(target) && *target != node);
        let mut heap = BinaryHeap::new();
        for entry in self.open.iter() {
            if !keep.contains(&entry.node) || entry.node == node {
                continue;
            }
            heap.push(OpenEntry {
                estimated_total: entry.estimated_total.saturating_sub(node_cost),
                cost: entry.cost.saturating_sub(node_cost),
                node: entry.node,
            });
        }
        self.open = heap;
        self.unloaded_boundary
            .retain(|candidate| keep.contains(candidate));
        self.unloaded_probes.clear();
        self.start = node;
        // The original continuous initial state belongs to the old start cell.
        self.initial = None;
        true
    }

    /// True when `candidate`'s parent chain passes through `stop`.
    fn reaches(&self, candidate: Node, stop: Node, verdicts: &mut HashMap<Node, bool>) -> bool {
        if let Some(known) = verdicts.get(&candidate) {
            return *known;
        }
        let mut chain: Vec<Node> = Vec::new();
        let mut cursor = candidate;
        let result;
        let mut steps = 0usize;
        loop {
            if let Some(known) = verdicts.get(&cursor) {
                result = *known;
                break;
            }
            if cursor == stop {
                result = true;
                break;
            }
            if cursor == self.start || steps > 200_000 {
                result = false;
                break;
            }
            chain.push(cursor);
            let Some((previous, _, _)) = self.came_from.get(&cursor) else {
                result = false;
                break;
            };
            cursor = *previous;
            steps += 1;
        }
        for node in chain {
            verdicts.insert(node, result);
        }
        result
    }

    /// Verified prefix of a route that is not finished yet: the chain from the
    /// search start to the frontier node the search would expand next (or, when
    /// the search is waiting for chunks, to the furthest boundary node). A tick
    /// loop can walk this prefix while the rest of the plan is still computed.
    pub fn best_partial_path(&self) -> Option<Path> {
        let mut target: Option<(u32, Node)> = None;
        for entry in self.open.iter() {
            let Some(&cost) = self.cost_so_far.get(&entry.node) else {
                continue;
            };
            if entry.cost != cost || entry.node == self.start {
                continue;
            }
            match target {
                Some((best, _)) if best <= entry.estimated_total => {}
                _ => target = Some((entry.estimated_total, entry.node)),
            }
        }
        if target.is_none() {
            for node in &self.unloaded_boundary {
                if *node == self.start {
                    continue;
                }
                let Some(&cost) = self.cost_so_far.get(node) else {
                    continue;
                };
                match target {
                    Some((best, _)) if best <= cost => {}
                    _ => target = Some((cost, *node)),
                }
            }
        }
        let (_, target) = target?;
        let mut nodes = vec![target];
        let mut edges = Vec::new();
        let mut inputs = Vec::new();
        let mut cursor = target;
        while cursor != self.start {
            let (previous, edge, exact) = self.came_from.get(&cursor)?;
            edges.push(*edge);
            inputs.push(exact.clone());
            nodes.push(*previous);
            cursor = *previous;
        }
        nodes.reverse();
        edges.reverse();
        inputs.reverse();
        let mut exact_inputs = HashMap::new();
        for (index, sequence) in inputs.into_iter().enumerate() {
            if let Some(sequence) = sequence {
                exact_inputs.insert(index, sequence);
            }
        }
        let ticks = edges.iter().map(|edge| edge.ticks).sum();
        Some(Path {
            nodes,
            edges,
            exact_inputs,
            ticks,
            expanded: self.expanded,
        })
    }
}

/// Result of one bounded A* slice.
#[derive(Debug)]
pub enum SearchProgress {
    Pending { expanded: usize },
    Complete(Path),
    Failed(PathError),
}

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
    /// Fall back to [`crate::jump::search_jump`] for a cell the strategy table
    /// cannot reach.
    ///
    /// Off by default because it is expensive: the exact search runs real
    /// physics thousands of times per query. It exists so a jump that a player
    /// can clear but the three named strategies cannot is found rather than
    /// reported impossible. Turn it on for parkour work, leave it off for long
    /// overland walks.
    pub exact_jump_fallback: bool,
    /// Cell distance at which the fallback is attempted. Only neighbours within
    /// this range are tried, so one unreachable cell cannot trigger a search for
    /// every cell in the map.
    pub exact_jump_radius: i32,
    /// Wall-clock cap on one `find_path` call, checked every few hundred
    /// expansions.
    ///
    /// `node_budget` bounds *work*, which is the right knob for a batch planner:
    /// the same query always takes the same time. It is the wrong knob for a
    /// caller that runs inside a 50 ms tick. On a phone, 40 000 expansions of
    /// real physics take seconds, and a tick loop that plans inline stalls the
    /// whole client for that long. A time budget lets the planner give up and
    /// report `TimedOut` honestly instead of freezing the caller.
    ///
    /// `None` means unbounded, which is what tests and batch tools want.
    pub time_budget: Option<Duration>,
    /// Collapse runs of level, same-direction walk edges into one physically
    /// verified sprint edge. On by default: without it the executor stops at
    /// every cell centre and a diagonal route zigzags, which is exactly the
    /// "one tick here, one tick there" gait the caller notices.
    pub smooth_paths: bool,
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
            exact_jump_fallback: false,
            exact_jump_radius: 5,
            time_budget: None,
            smooth_paths: true,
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
    move_cache: HashMap<(Node, u8, u8, u8), Option<Edge>>,
    /// Memoised exact jump searches, keyed by quantised start/target.
    ///
    /// A route search revisits the same pair of cells from different paths;
    /// without this the input-space search runs again for every visit, which is
    /// where the planner's time goes on a map with real gaps.
    jump_cache: crate::jump::JumpCache,
    /// Deadline of the current bounded slice. Exact jump searches check it
    /// between candidates so a single expansion cannot hold the tick loop for
    /// seconds; a truncated expansion is retried instead of committed.
    slice_deadline: Option<Instant>,
    /// Frontier rescue is an offline-only facility. The live pilot must keep
    /// its clean "frontier exhausted" verdict; only `find_path_offline` has a
    /// wall-clock budget large enough to try exact-input jumps.
    rescue_enabled: bool,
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
            Self::SprintJump => SPRINT_RUN_UP,
        }
    }

    /// The shared input plan for this strategy at a given yaw.
    const fn plan(self, yaw: f64) -> MovePlan {
        MovePlan {
            yaw,
            sprint: matches!(self, Self::SprintJump),
            jumps: !matches!(self, Self::Walk),
            run_up: self.run_up(),
            air_yaw: None,
        }
    }

    const fn jumps(self) -> bool {
        !matches!(self, Self::Walk)
    }
}

const STRATEGIES: [Strategy; 3] = [Strategy::Walk, Strategy::Jump, Strategy::SprintJump];

/// Mid-air yaw offsets, in degrees, tried on jump edges.
///
/// A jump takes off along `yaw` and can then turn, because vanilla air
/// acceleration follows the current facing. Without these the planner can only
/// jump dead straight, so a platform that is reachable by curving in the air —
/// the single most common parkour move — looks unreachable.
const AIR_TURN_DEGREES: [f64; 4] = [0.0, 22.5, -22.5, 45.0];

/// How many nearby cells the exact jump search is allowed to try per node.
///
/// Each attempt runs a full beam search, so this is the knob that keeps a
/// parkour search finite instead of turning every expansion into a second-long
/// physics sweep.
const EXACT_JUMP_CANDIDATES: usize = 12;
/// Cells probed with the exact input search each time a fully loaded frontier
/// runs dry, and how many such rounds one search may pay for.
const RESCUE_CANDIDATES: usize = 6;
const MAX_RESCUES: u32 = 8;
/// Exact jumps tried per rescued node. Four is enough for a corner-curving or
/// delayed take-off; a full 24-candidate sweep would need a slice per attempt.
/// Exact jumps considered per rescued node across all its slices.
const RESCUE_JUMP_ATTEMPTS: usize = 12;
/// Upper bound on offline rescue slices. Every slice either finishes a beam
/// search or records it in the jump cache, so this is work, not idle waiting.
const MAX_OFFLINE_SLICES: usize = 4096;
/// A rescue gets its own wall-clock budget, independent of the A* slice
/// deadline. The daemon tick is 50ms; 35ms leaves room for the rest of it.
const RESCUE_SLICE_BUDGET: std::time::Duration = std::time::Duration::from_millis(35);
/// A cheap beam used only for the sliced frontier rescue. The default search
/// (beam 192 / 32 yaws / 3 attempts / 60 ticks) needs hundreds of milliseconds,
/// which cannot fit inside the daemon's 50 ms tick: the slice deadline expires
/// after the first candidate and the same node is replayed forever. A coarse
/// beam of a few thousand physics ticks fits in a few milliseconds, so each
/// slice can actually finish several candidates and the rescue advances.
fn rescue_jump_config() -> crate::jump::JumpSearchConfig {
    // Middle ground: the coarse beam (32/8/1) completed all 8 rounds without
    // finding a jump, the default (192/32/3/60) makes a tick long enough to
    // kill the connection. This keeps the physics tick small enough for the
    // 35ms rescue budget while holding a curving take-off in the beam.
    crate::jump::JumpSearchConfig {
        max_ticks: 40,
        beam: 64,
        yaw_samples: 16,
        yaw_span: 12.0,
        attempts: 2,
    }
}

/// How one `exact_edges` call is scoped: cache, candidate cap, beam settings
/// and the resume cursor. Bundled so the method stays under clippy's argument
/// limit while still making every rescue slice resumable.
struct ExactPlan<'a> {
    cache: &'a mut crate::jump::JumpCache,
    limit: usize,
    config: crate::jump::JumpSearchConfig,
    skip: usize,
}

/// A node's outgoing edges: named-strategy edges plus exact input sequences.
type EdgeSet = (Vec<Edge>, Vec<(Node, Vec<crate::jump::InputTick>)>);

/// How often a search may re-open its frontier because chunks it was waiting
/// for finally arrived. Bounded so terrain that never loads (a world border,
/// a neighbouring dimension) still ends as a reported failure.
pub const MAX_WORLD_REOPENS: u32 = 64;

/// Slices a search may sit on an empty frontier waiting for chunks before it
/// reports NoPath. At 20 tps this is 60 seconds of wall time.
pub const MAX_WORLD_WAIT_SLICES: u32 = 1200;

/// Longest run of edges a shortcut may replace. Bounded so smoothing a long
/// route stays linear instead of becoming a quadratic scan.
const SMOOTH_MAX_SPAN: usize = 24;

/// Continuous kinematic state at the instant navigation begins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovementState {
    /// Player feet position in world coordinates.
    pub position: [f64; 3],
    /// Per-tick velocity in world coordinates.
    pub velocity: [f64; 3],
    /// Whether Vanilla currently considers the player grounded.
    pub on_ground: bool,
}

impl MovementState {
    /// Construct a state sampled from the live player.
    pub const fn new(position: [f64; 3], velocity: [f64; 3], on_ground: bool) -> Self {
        Self {
            position,
            velocity,
            on_ground,
        }
    }

    fn is_finite(self) -> bool {
        self.position.iter().all(|value| value.is_finite())
            && self.velocity.iter().all(|value| value.is_finite())
    }
}
/// Consecutive non-improving ticks before a shortcut replay is rejected.
const SHORTCUT_STALL_TICKS: u32 = 4;
/// Consecutive non-improving grounded ticks before a first-edge simulation is
/// considered blocked. The longer window permits braking/reversing live inertia.
const INITIAL_MOVE_STALL_TICKS: u32 = 8;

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
            jump_cache: crate::jump::JumpCache::new(),
            slice_deadline: None,
            rescue_enabled: false,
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

    /// Plan a route from a cell-derived start position.
    ///
    /// This compatibility entry point retains the canonical-centre initial
    /// condition used by offline callers and deterministic reference tests.
    pub fn find_path(&mut self, start: Node, goal: Node) -> Result<Path, PathError> {
        self.find_path_internal(start, goal, None)
    }

    /// Plan from the player's actual continuous position and velocity.
    ///
    /// The initial state is used only for the first A* expansion, then the
    /// search returns to the bounded cell graph. The first edge and the path
    /// smoother therefore verify the same initial condition the executor will
    /// receive, without making the entire search state space continuous.
    /// Plan a whole route synchronously, outside the client tick loop.
    ///
    /// The persistent frontier is reused here for a different reason than in
    /// `Pilot`: with no 50 ms tick to protect, the exact-input fallback can run
    /// with the full beam and a wall-clock deadline measured in seconds. A
    /// `Pending` result is one rescue slice or one chunk wait, so the caller
    /// simply advances again until the frontier completes, fails, or the budget
    /// expires. This is the only place an expensive exact jump search may run.
    pub fn find_path_offline(
        &mut self,
        initial: MovementState,
        goal: Node,
        budget: std::time::Duration,
    ) -> Result<Path, PathError> {
        let saved = self.options.clone();
        // Bound each slice as well as the whole call: with `time_budget = None`
        // a single `advance_path_search` can run for the entire HTTP request,
        // and the probe's 10 s client timeout turns that into a socket error
        // instead of a navigation verdict. Turning on `exact_jump_fallback`
        // here would also attach a beam search to every A* expansion
        // (thousands of nodes); the rescue branch calls `exact_edges` directly.
        self.options.time_budget = Some(budget);
        self.rescue_enabled = true;
        let result = self.offline_search(initial, goal, budget);
        self.options = saved;
        self.rescue_enabled = false;
        self.slice_deadline = None;
        result
    }

    fn offline_search(
        &mut self,
        initial: MovementState,
        goal: Node,
        budget: std::time::Duration,
    ) -> Result<Path, PathError> {
        let mut search = self.begin_path_search_from_state(initial, goal)?;
        let started = Instant::now();
        let mut slices = 0usize;
        while started.elapsed() < budget && slices < MAX_OFFLINE_SLICES {
            slices += 1;
            self.slice_deadline = Some(Instant::now() + (budget - started.elapsed()));
            match self.advance_path_search(&mut search, usize::MAX) {
                SearchProgress::Complete(path) => return Ok(path),
                SearchProgress::Failed(error) => return Err(error),
                SearchProgress::Pending { .. } => {}
            }
        }
        Err(PathError::TimedOut {
            expanded: search.expanded(),
            elapsed_ms: started.elapsed().as_millis(),
        })
    }

    pub fn find_path_from_state(
        &mut self,
        initial: MovementState,
        goal: Node,
    ) -> Result<Path, PathError> {
        let start = node_at(initial.position);
        if !initial.is_finite()
            || !self.physics.free(initial.position)
            || (initial.on_ground && !self.physics.supported(initial.position))
            || (self.options.forbid_hazard && self.touches_hazard(start))
        {
            return Err(PathError::StartNotStanding(start));
        }
        if !initial.on_ground && !self.physics.in_liquid(initial.position) && start == goal {
            // Being airborne inside the goal cell is not an arrival: the player
            // is still falling through it. There is no cell state to expand until
            // landing, so this must not be reported as a zero-edge success.
            //
            // It is *not* a planning failure either. The caller is airborne over
            // its own waypoint, which happens on every descending jump, and the
            // correct answer is "nothing to plan yet - ask again next tick".
            // `TimedOut` carries exactly that meaning: no conclusion, retry.
            return Err(PathError::TimedOut {
                expanded: 0,
                elapsed_ms: 0,
            });
        }
        self.find_path_internal(start, goal, Some(initial))
    }

    /// Begin a persistent search from the exact live player state.
    ///
    /// The frontier can be advanced across client ticks; the first expansion
    /// retains the exact position and velocity used by the physics proof.
    pub fn begin_path_search_from_state(
        &mut self,
        initial: MovementState,
        goal: Node,
    ) -> Result<PathSearch, PathError> {
        let start = node_at(initial.position);
        self.validate_initial_state(initial, start)?;
        if !initial.on_ground && !self.physics.in_liquid(initial.position) && start == goal {
            return Err(PathError::TimedOut {
                expanded: 0,
                elapsed_ms: 0,
            });
        }
        if !self.is_standable(goal) && !self.node_unloaded(goal) {
            // A goal in a chunk the client has not received yet is not a
            // verdict. The search starts anyway and reaches it once it streams.
            return Err(PathError::GoalNotStanding(goal));
        }
        Ok(self.new_path_search(start, goal, Some(initial), None))
    }

    /// Begin a persistent search to the cheapest reachable member of a set of
    /// legal standing positions. Invalidated/unloaded goals are filtered against
    /// the current world snapshot before the frontier is created.
    pub fn begin_path_search_to_any_from_state(
        &mut self,
        initial: MovementState,
        goals: &[Node],
    ) -> Result<PathSearch, PathError> {
        let Some(first_goal) = goals.first().copied() else {
            return Err(PathError::NoPath {
                expanded: 0,
                budget: self.options.node_budget,
            });
        };
        let start = node_at(initial.position);
        self.validate_initial_state(initial, start)?;
        let valid_goals = goals
            .iter()
            .copied()
            .filter(|goal| self.is_standable(*goal))
            .collect::<HashSet<_>>();
        if valid_goals.is_empty() {
            return Err(PathError::GoalNotStanding(first_goal));
        }
        if !initial.on_ground
            && !self.physics.in_liquid(initial.position)
            && valid_goals.contains(&start)
        {
            return Err(PathError::TimedOut {
                expanded: 0,
                elapsed_ms: 0,
            });
        }
        let goal = *valid_goals.iter().next().expect("non-empty goal set");
        Ok(self.new_path_search(start, goal, Some(initial), Some(valid_goals)))
    }

    fn validate_initial_state(&self, initial: MovementState, start: Node) -> Result<(), PathError> {
        if !initial.is_finite()
            || !self.physics.free(initial.position)
            || (initial.on_ground && !self.physics.supported(initial.position))
            || (self.options.forbid_hazard && self.touches_hazard(start))
        {
            return Err(PathError::StartNotStanding(start));
        }
        Ok(())
    }

    fn new_path_search(
        &self,
        start: Node,
        goal: Node,
        initial: Option<MovementState>,
        goals: Option<HashSet<Node>>,
    ) -> PathSearch {
        let goal_bounds = goals.as_ref().map(|set| {
            let min_x = set.iter().map(|node| node.x).min().unwrap_or(start.x);
            let max_x = set.iter().map(|node| node.x).max().unwrap_or(start.x);
            let min_z = set.iter().map(|node| node.z).min().unwrap_or(start.z);
            let max_z = set.iter().map(|node| node.z).max().unwrap_or(start.z);
            (min_x, max_x, min_z, max_z)
        });
        let can_arrive =
            initial.is_none_or(|state| state.on_ground || self.physics.in_liquid(state.position));
        let already_arrived = if let Some(set) = goals.as_ref() {
            set.contains(&start) && can_arrive
        } else {
            (self.options.goal_tolerance > 0.0
                && start.distance_to(goal) <= self.options.goal_tolerance
                || start == goal)
                && can_arrive
        };
        let mut open = BinaryHeap::new();
        let mut cost_so_far = HashMap::new();
        let completed = if already_arrived {
            Some(Path {
                nodes: vec![start],
                edges: Vec::new(),
                exact_inputs: HashMap::new(),
                ticks: 0,
                expanded: 1,
            })
        } else {
            cost_so_far.insert(start, 0);
            let heuristic = if let Some((min_x, max_x, min_z, max_z)) = goal_bounds {
                self.heuristic_to_bounds(start, min_x, max_x, min_z, max_z)
            } else {
                self.heuristic(start, goal)
            };
            open.push(OpenEntry {
                estimated_total: heuristic,
                cost: 0,
                node: start,
            });
            None
        };
        PathSearch {
            start,
            goal,
            tolerance: self.options.goal_tolerance,
            budget: self.options.node_budget,
            open,
            cost_so_far,
            came_from: HashMap::new(),
            goals,
            goal_bounds,
            initial,
            expanded: 0,
            completed,
            unloaded_boundary: Vec::new(),
            unloaded_probes: Vec::new(),
            reopens: 0,
            wait_slices: 0,
            rescue_pending: Vec::new(),
            rescued: HashSet::new(),
            rescues: 0,
            jump_cache: crate::jump::JumpCache::new(),
        }
    }

    /// Advance at most the requested number of fresh A* nodes. A new Navigator
    /// can be constructed by the caller each tick, so collision queries see
    /// current chunks and block updates while the frontier remains persistent.
    pub fn advance_path_search(
        &mut self,
        search: &mut PathSearch,
        max_expansions: usize,
    ) -> SearchProgress {
        if let Some(path) = search.completed.take() {
            return SearchProgress::Complete(self.smooth_path(path, search.initial));
        }
        let max_expansions = max_expansions.max(1);
        let mut expanded_this_call = 0usize;
        let started = Instant::now();
        self.slice_deadline = self.options.time_budget.map(|budget| started + budget);

        // The previous slice exhausted the open heap on terrain that had not
        // streamed in. Re-probe those cells: if any of them arrived, the
        // boundary nodes go back into the heap and the same search continues
        // from its breakpoint instead of restarting or giving up.
        if search.open.is_empty() && !search.unloaded_boundary.is_empty() {
            self.refresh_unloaded_probes(search);
        }
        if search.open.is_empty()
            && !search.unloaded_boundary.is_empty()
            && !self.reopen_unloaded_boundary(search)
        {
            search.wait_slices = search.wait_slices.saturating_add(1);
            if search.wait_slices >= MAX_WORLD_WAIT_SLICES {
                return SearchProgress::Failed(self.unloaded_failure(search));
            }
            return SearchProgress::Pending {
                expanded: search.expanded,
            };
        }
        search.wait_slices = 0;

        loop {
            if self
                .options
                .time_budget
                .is_some_and(|budget| started.elapsed() >= budget)
            {
                return SearchProgress::Pending {
                    expanded: search.expanded,
                };
            }
            let Some(entry) = search.open.pop() else {
                if !search.unloaded_boundary.is_empty() {
                    if search.reopens < MAX_WORLD_REOPENS {
                        search.wait_slices = search.wait_slices.saturating_add(1);
                        if search.wait_slices >= MAX_WORLD_WAIT_SLICES {
                            return SearchProgress::Failed(self.unloaded_failure(search));
                        }
                        // The only frontier left is terrain the client has not
                        // received. That is not a verdict about the world: keep
                        // the search and wait for the chunks.
                        return SearchProgress::Pending {
                            expanded: search.expanded,
                        };
                    }
                    return SearchProgress::Failed(self.unloaded_failure(search));
                }
                if self.rescue_enabled
                    && let Some((node, skip)) = self.next_rescue(search)
                {
                    let (named_set, _) = if node == search.start && search.initial.is_some() {
                        self.edges_from_with_state_bounded(node, search.initial)
                    } else {
                        (self.edges_from_bounded(node).0, false)
                    };
                    let mut edges = named_set.0;
                    let named_len = edges.len();
                    let mut exact = Vec::new();
                    // The A* slice deadline was set at the start of this call
                    // and is nearly spent by the time the open heap runs dry.
                    // A rescue needs its own budget or the second candidate
                    // always reports truncation and the same node is replayed
                    // forever (jump cache stuck at one entry per node).
                    // Offline planning has no tick to protect: leave the
                    // deadline unset so `exact_edges` can finish its whole
                    // candidate list in one slice. In the live loop the A*
                    // slice budget is nearly spent by now, so the rescue gets
                    // a small independent one instead.
                    self.slice_deadline = if self.rescue_enabled {
                        // Offline: `advance_path_search` already set the
                        // absolute slice deadline to the whole remaining
                        // request budget. Do not shrink it to the live tick's
                        // 35 ms, or every offline rescue still gets one
                        // candidate per slice and never reaches the jumps.
                        self.slice_deadline
                    } else {
                        self.options
                            .time_budget
                            .map(|_| Instant::now() + RESCUE_SLICE_BUDGET)
                    };
                    let mut attempted = 0usize;
                    let truncated = self.exact_edges(
                        node,
                        None,
                        &mut edges,
                        &mut exact,
                        ExactPlan {
                            cache: &mut search.jump_cache,
                            limit: RESCUE_JUMP_ATTEMPTS.saturating_sub(skip),
                            config: rescue_jump_config(),
                            skip,
                        },
                        &mut attempted,
                    );
                    if truncated {
                        let next = skip.saturating_add(attempted);
                        if next < RESCUE_JUMP_ATTEMPTS {
                            search.rescue_pending.insert(0, (node, next));
                        }
                        return SearchProgress::Pending {
                            expanded: search.expanded,
                        };
                    }
                    let Some(&base_cost) = search.cost_so_far.get(&node) else {
                        return SearchProgress::Failed(self.frontier_failure(search));
                    };
                    let mut added = 0usize;
                    for edge in edges.into_iter().skip(named_len) {
                        let next_cost = base_cost.saturating_add(edge.ticks);
                        if search
                            .cost_so_far
                            .get(&edge.to)
                            .is_some_and(|existing| next_cost >= *existing)
                        {
                            continue;
                        }
                        let sequence = exact
                            .iter()
                            .find(|(to, _)| *to == edge.to)
                            .map(|(_, inputs)| inputs.clone());
                        search.cost_so_far.insert(edge.to, next_cost);
                        search.came_from.insert(edge.to, (node, edge, sequence));
                        let heuristic =
                            if let Some((min_x, max_x, min_z, max_z)) = search.goal_bounds {
                                self.heuristic_to_bounds(edge.to, min_x, max_x, min_z, max_z)
                            } else {
                                self.heuristic(edge.to, search.goal)
                            };
                        search.open.push(OpenEntry {
                            estimated_total: next_cost.saturating_add(heuristic),
                            cost: next_cost,
                            node: edge.to,
                        });
                        added += 1;
                    }
                    let _ = added;
                    return SearchProgress::Pending {
                        expanded: search.expanded,
                    };
                }
                return SearchProgress::Failed(self.frontier_failure(search));
            };
            let node = entry.node;
            if entry.cost > *search.cost_so_far.get(&node).unwrap_or(&u32::MAX) {
                continue;
            }
            let reached = if let Some(goals) = search.goals.as_ref() {
                goals.contains(&node)
            } else if search.tolerance > 0.0 {
                node.distance_to(search.goal) <= search.tolerance
            } else {
                node == search.goal
            };
            if reached {
                let path = self.reconstruct(
                    &search.came_from,
                    search.start,
                    node,
                    entry.cost,
                    search.expanded,
                );
                return SearchProgress::Complete(self.smooth_path(path, search.initial));
            }
            if search.expanded >= search.budget {
                return SearchProgress::Failed(PathError::NoPath {
                    expanded: search.expanded.saturating_add(1),
                    budget: search.budget,
                });
            }

            self.note_unloaded_neighbours(search, node);
            let ((edges, exact), truncated) = if node == search.start && entry.cost == 0 {
                self.edges_from_with_state_bounded(node, search.initial)
            } else {
                self.edges_from_bounded(node)
            };
            if truncated {
                // The slice ran out of wall clock in the middle of this node's
                // exact jump candidates. Put the node back untouched and resume
                // next tick: a partial edge set would hide routes.
                search.open.push(entry);
                return SearchProgress::Pending {
                    expanded: search.expanded,
                };
            }
            search.expanded += 1;
            expanded_this_call += 1;
            for edge in edges {
                let next_cost = entry.cost.saturating_add(edge.ticks);
                let better = match search.cost_so_far.get(&edge.to) {
                    Some(existing) => next_cost < *existing,
                    None => true,
                };
                if !better {
                    continue;
                }
                let sequence = exact
                    .iter()
                    .find(|(to, _)| *to == edge.to)
                    .map(|(_, inputs)| inputs.clone());
                search.cost_so_far.insert(edge.to, next_cost);
                search.came_from.insert(edge.to, (node, edge, sequence));
                let heuristic = if let Some((min_x, max_x, min_z, max_z)) = search.goal_bounds {
                    self.heuristic_to_bounds(edge.to, min_x, max_x, min_z, max_z)
                } else {
                    self.heuristic(edge.to, search.goal)
                };
                search.open.push(OpenEntry {
                    estimated_total: next_cost.saturating_add(heuristic),
                    cost: next_cost,
                    node: edge.to,
                });
            }

            if expanded_this_call >= max_expansions {
                return SearchProgress::Pending {
                    expanded: search.expanded,
                };
            }
        }
    }

    fn find_path_internal(
        &mut self,
        mut start: Node,
        goal: Node,
        initial: Option<MovementState>,
    ) -> Result<Path, PathError> {
        if initial.is_none() && !self.is_standable(start) {
            // Legacy callers may provide a node while the player is falling.
            // Settle that canonical start before searching.
            let from = self.start_position(start);
            let (settled, _) = {
                let physics = &mut self.physics;
                physics.settle(from, 40)
            };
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
        if let Some(state) = initial
            && (state.on_ground || self.physics.in_liquid(state.position))
            && start == goal
        {
            return Ok(Path {
                nodes: vec![start],
                edges: Vec::new(),
                exact_inputs: HashMap::new(),
                ticks: 0,
                expanded: 1,
            });
        }
        if !self.is_standable(goal) {
            return Err(PathError::GoalNotStanding(goal));
        }
        let path = self.search(start, goal, initial)?;
        Ok(self.smooth_path(path, initial))
    }

    fn search(
        &mut self,
        start: Node,
        goal: Node,
        initial: Option<MovementState>,
    ) -> Result<Path, PathError> {
        // The synchronous entry point bounds itself with the wall-clock budget
        // at the top of the loop; there is no per-candidate slice deadline.
        self.slice_deadline = None;
        let tolerance = self.options.goal_tolerance;
        let can_arrive_at_initial_node =
            initial.is_none_or(|state| state.on_ground || self.physics.in_liquid(state.position));
        let reached = |node: Node| {
            if tolerance > 0.0 {
                node.distance_to(goal) <= tolerance
            } else {
                node == goal
            }
        };

        if reached(start) && can_arrive_at_initial_node {
            return Ok(Path {
                nodes: vec![start],
                edges: Vec::new(),
                exact_inputs: HashMap::new(),
                ticks: 0,
                expanded: 1,
            });
        }

        let mut open: BinaryHeap<OpenEntry> = BinaryHeap::new();
        let mut cost_so_far: HashMap<Node, u32> = HashMap::new();
        let mut came_from: HashMap<Node, (Node, Edge, Option<Vec<crate::jump::InputTick>>)> =
            HashMap::new();
        let mut expanded = 0usize;

        cost_so_far.insert(start, 0);
        open.push(OpenEntry {
            estimated_total: self.heuristic(start, goal),
            cost: 0,
            node: start,
        });

        let started = Instant::now();
        while let Some(entry) = open.pop() {
            let node = entry.node;
            if entry.cost > *cost_so_far.get(&node).unwrap_or(&u32::MAX) {
                continue;
            }
            if reached(node) && (node != start || can_arrive_at_initial_node) {
                return Ok(self.reconstruct(&came_from, start, node, entry.cost, expanded));
            }
            expanded += 1;
            if expanded > self.options.node_budget {
                return Err(PathError::NoPath {
                    expanded,
                    budget: self.options.node_budget,
                });
            }
            // Checked every expansion. A stride was wrong here: a short query
            // could finish before the first check, so a zero budget reported
            // success and the timeout looked like it worked when it never ran.
            // `Instant::now` is tens of nanoseconds against a physics tick of
            // microseconds, so the check is not what costs time.
            // `>=`, not `>`: a zero budget has to mean "no time at all", and
            // `elapsed() > 0ns` can be false on a fast machine, which would let a
            // zero-budget search run to completion and look like it succeeded.
            if let Some(budget) = self.options.time_budget
                && started.elapsed() >= budget
            {
                return Err(PathError::TimedOut {
                    expanded,
                    elapsed_ms: started.elapsed().as_millis(),
                });
            }

            let ((edges, exact), _) = if node == start && entry.cost == 0 {
                self.edges_from_with_state_bounded(node, initial)
            } else {
                self.edges_from_bounded(node)
            };
            for edge in edges {
                let next_cost = entry.cost.saturating_add(edge.ticks);
                let better = match cost_so_far.get(&edge.to) {
                    Some(existing) => next_cost < *existing,
                    None => true,
                };
                if !better {
                    continue;
                }
                // A found input sequence must travel with its edge, or the
                // reconstruct step has no way to replay it.
                let sequence = exact
                    .iter()
                    .find(|(to, _)| *to == edge.to)
                    .map(|(_, inputs)| inputs.clone());
                cost_so_far.insert(edge.to, next_cost);
                came_from.insert(edge.to, (node, edge, sequence));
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
        came_from: &HashMap<Node, (Node, Edge, Option<Vec<crate::jump::InputTick>>)>,
        start: Node,
        goal: Node,
        ticks: u32,
        expanded: usize,
    ) -> Path {
        let mut nodes = vec![goal];
        let mut edges = Vec::new();
        let mut inputs = Vec::new();
        let mut cursor = goal;
        while cursor != start {
            let Some((previous, edge, exact)) = came_from.get(&cursor) else {
                break;
            };
            edges.push(*edge);
            inputs.push(exact.clone());
            nodes.push(*previous);
            cursor = *previous;
        }
        nodes.reverse();
        edges.reverse();
        inputs.reverse();
        let mut exact_inputs = HashMap::new();
        for (index, sequence) in inputs.into_iter().enumerate() {
            if let Some(sequence) = sequence {
                exact_inputs.insert(index, sequence);
            }
        }
        Path {
            nodes,
            edges,
            exact_inputs,
            ticks,
            expanded,
        }
    }

    /// Collapse level, same-direction runs of walk edges into physically
    /// verified sprint shortcuts. The A* path is only a reachability proof; the
    /// executor replays edges one at a time and stops at every cell centre, so a
    /// ten-block straight line becomes ten starts and stops. A shortcut is kept
    /// only if the *same physics the planner uses* walks it without leaving the
    /// ground, touching liquid or hazard, or stalling against a wall.
    /// Replay one original edge exactly as the executor does and return the
    /// resulting state. This is also used after an unshortened edge so later
    /// shortcuts are verified from the path the executor will actually have run.
    fn replay_edge_state(
        &mut self,
        path: &Path,
        index: usize,
        state: MovementState,
    ) -> Option<MovementState> {
        let mut position = state.position;
        let mut velocity = state.velocity;
        let mut on_ground = state.on_ground;
        let edge = *path.edges.get(index)?;
        if edge.jump && (!edge.exact || index != 0) {
            velocity[0] = 0.0;
            velocity[2] = 0.0;
        }

        let plan = edge.plan();
        let mut jumped = false;
        let (target_x, target_z) = edge.to.block_center();
        let mut best_distance = {
            let dx = position[0] - target_x;
            let dz = position[2] - target_z;
            (dx * dx + dz * dz).sqrt()
        };
        let mut idle = 0u32;
        let tick_budget = edge.duration.max(24).saturating_add(16);
        let tolerance = if edge.airborne { 0.70 } else { 0.35 };
        let exact = path.exact_inputs.get(&index);

        for tick_index in 0..tick_budget {
            let in_liquid_before_tick = self.physics.in_liquid(position);
            let input = match exact.and_then(|inputs| inputs.get(tick_index as usize)) {
                Some(input) => TickInput {
                    forward: input.forward,
                    strafe: input.strafe,
                    yaw: input.yaw,
                    jump: input.jump,
                    sneak: false,
                    sprint: input.sprint,
                    flying: false,
                },
                None => {
                    plan.input_with_air(tick_index, &mut jumped, in_liquid_before_tick, !on_ground)
                }
            };

            let tick = self.physics.tick(position, velocity, input);
            position = tick.position;
            velocity = tick.velocity;
            on_ground = tick.on_ground;

            let in_liquid_after_tick = self.physics.in_liquid(position);
            let can_arrive = in_liquid_after_tick || on_ground;
            let dx = position[0] - target_x;
            let dz = position[2] - target_z;
            let distance = (dx * dx + dz * dz).sqrt();
            if (distance <= tolerance || node_at(position) == edge.to) && can_arrive {
                return Some(MovementState::new(position, velocity, on_ground));
            }

            if distance < best_distance - 1.0e-4 {
                best_distance = distance;
                idle = 0;
            } else {
                idle = idle.saturating_add(1);
            }
            if idle >= 20 {
                return None;
            }
        }

        None
    }

    fn smooth_path(&mut self, path: Path, initial: Option<MovementState>) -> Path {
        if !self.options.smooth_paths || path.edges.len() < 2 {
            return path;
        }
        let mut nodes = vec![path.nodes[0]];
        let mut edges = Vec::with_capacity(path.edges.len());
        let mut exact_inputs = HashMap::new();
        let mut state = Some(initial.unwrap_or_else(|| {
            MovementState::new(self.start_position(path.nodes[0]), [0.0, 0.0, 0.0], true)
        }));
        let mut i = 0;
        while i < path.edges.len() {
            let last = (i + SMOOTH_MAX_SPAN).min(path.edges.len());
            let mut best = None;
            // Longest first: one long verified edge beats several short ones.
            // The state is advanced through the already-smoothed prefix, so a
            // second shortcut starts at the first shortcut's real endpoint and
            // retains its momentum.
            if let Some(start_state) = state {
                for j in (i + 1..=last).rev() {
                    if let Some((edge, end_state)) = self.try_shortcut(&path, i, j, start_state) {
                        best = Some((j, edge, end_state));
                        break;
                    }
                }
            }
            match best {
                Some((j, edge, end_state)) => {
                    nodes.push(path.nodes[j]);
                    edges.push(edge);
                    state = Some(end_state);
                    i = j;
                }
                None => {
                    nodes.push(path.nodes[i + 1]);
                    edges.push(path.edges[i]);
                    if let Some(current_state) = state {
                        state = self.replay_edge_state(&path, i, current_state);
                    }
                    if let Some(inputs) = path.exact_inputs.get(&i) {
                        exact_inputs.insert(edges.len() - 1, inputs.clone());
                    }
                    i += 1;
                }
            }
        }
        // Exact input sequences survive for edges that were not collapsed.
        Path {
            ticks: edges.iter().map(|edge| edge.ticks).sum(),
            nodes,
            edges,
            exact_inputs,
            expanded: path.expanded,
        }
    }

    /// Try to replace `path.edges[i..j]` with one level sprint edge from
    /// `nodes[i]` to `nodes[j]`. Every intermediate step must be a plain grounded
    /// walk on the same height; the straight line is then replayed with the real
    /// physics and rejected the moment it leaves the ground, enters liquid,
    /// touches a hazard or stops making progress.
    fn try_shortcut(
        &mut self,
        path: &Path,
        i: usize,
        j: usize,
        start_state: MovementState,
    ) -> Option<(Edge, MovementState)> {
        let from = path.nodes[i];
        let to = path.nodes[j];
        if from.y != to.y || from.horizontal_gap(to) < 2 {
            return None;
        }
        for k in i..j {
            let edge = path.edges[k];
            if edge.exact || edge.jump || edge.airborne || path.nodes[k + 1].y != from.y {
                return None;
            }
        }
        if self.touches_hazard(to) {
            return None;
        }

        // Aim from the actual continuous position, not the geometric centre
        // of the source cell. The state comes from replaying the selected prefix
        // with the executor's edge hand-offs and velocity rules.
        let mut position = start_state.position;
        let mut velocity = start_state.velocity;
        let mut on_ground = start_state.on_ground;
        let (tx, tz) = to.block_center();
        let dx = tx - position[0];
        let dz = tz - position[2];
        if dx * dx + dz * dz <= 1.0e-8 {
            return None;
        }
        let yaw = (-dx).atan2(dz).to_degrees();
        if !on_ground {
            // The shortcut is a ground move; starting it mid-air would be a
            // different move than the one being verified.
            return None;
        }
        if !self.physics.free(position) {
            return None;
        }

        let plan = MovePlan {
            yaw,
            sprint: true,
            jumps: false,
            run_up: 0,
            air_yaw: None,
        };
        let mut jumped = false;
        let mut ticks = 0u32;
        let budget = ((j - i) * 8 + 24) as u32;
        let mut last_distance = (dx * dx + dz * dz).sqrt();
        let mut stall = 0u32;

        while ticks < budget {
            if self.physics.in_liquid(position) {
                return None;
            }
            let input = plan.input(ticks, &mut jumped, false);
            let tick = self.physics.tick(position, velocity, input);
            position = tick.position;
            velocity = tick.velocity;
            on_ground = tick.on_ground;
            if !on_ground {
                return None;
            }
            if self.touches_hazard(node_at(position)) {
                return None;
            }
            // A player does not stop at the centre of every block. The route
            // graph uses cells for reachability, but a continuous sprint edge
            // ends as soon as the feet enter the destination cell while the
            // player is grounded and the actual footprint still has support.
            // This preserves the cell-level A* proof without imposing an
            // artificial centre-seeking gait on the executor.
            if node_at(position) == to
                && on_ground
                && self.physics.supported(position)
                && self.physics.free(position)
            {
                let measured = ticks + 1;
                return Some((
                    Edge {
                        to,
                        yaw,
                        jump: false,
                        sprint: true,
                        ticks: measured,
                        duration: measured,
                        airborne: false,
                        air_turn: 0.0,
                        exact: false,
                    },
                    MovementState::new(position, velocity, on_ground),
                ));
            }
            let remaining_dx = position[0] - tx;
            let remaining_dz = position[2] - tz;
            let distance = (remaining_dx * remaining_dx + remaining_dz * remaining_dz).sqrt();
            if distance >= last_distance - 1.0e-4 {
                stall += 1;
            } else {
                stall = 0;
            }
            if stall > SHORTCUT_STALL_TICKS {
                return None;
            }
            last_distance = distance;
            ticks += 1;
        }
        None
    }

    /// Admissible horizontal estimate to a rectangular set of goals.
    /// Vertical distance is omitted, which weakens but cannot overestimate it.
    fn heuristic_to_bounds(
        &self,
        from: Node,
        min_x: i32,
        max_x: i32,
        min_z: i32,
        max_z: i32,
    ) -> u32 {
        let dx = if from.x < min_x {
            min_x - from.x
        } else if from.x > max_x {
            from.x - max_x
        } else {
            0
        };
        let dz = if from.z < min_z {
            min_z - from.z
        } else if from.z > max_z {
            from.z - max_z
        } else {
            0
        };
        ((f64::from(dx).powi(2) + f64::from(dz).powi(2)).sqrt() * 3.5) as u32
    }

    /// Admissible estimate in ticks. The fastest vanilla horizontal travel is a
    /// sprint at 0.286 blocks/tick, i.e. 3.50 ticks per block, so this never
    /// overestimates.
    fn heuristic(&self, from: Node, to: Node) -> u32 {
        (from.distance_to(to) * 3.5) as u32
    }

    fn edges_from_bounded(&mut self, node: Node) -> (EdgeSet, bool) {
        self.edges_from_with_state_bounded(node, None)
    }

    fn edges_from_with_state_bounded(
        &mut self,
        node: Node,
        initial: Option<MovementState>,
    ) -> (EdgeSet, bool) {
        let mut edges = Vec::new();
        let mut exact: Vec<(Node, Vec<crate::jump::InputTick>)> = Vec::new();
        for (direction_index, direction) in DIRECTIONS.iter().enumerate() {
            let diagonal = direction.0 != 0 && direction.1 != 0;
            // Diagonals only walk: a diagonal *take-off* needs a 45-degree yaw
            // the executor cannot reproduce reliably. Curving in the air is a
            // different matter and is covered by `AIR_TURN_DEGREES` below.
            let initial_in_liquid =
                initial.is_some_and(|state| self.physics.in_liquid(state.position));
            let airborne_dry = initial.is_some_and(|state| !state.on_ground && !initial_in_liquid);
            let strategies: &[Strategy] = if diagonal || airborne_dry || initial_in_liquid {
                &STRATEGIES[..1]
            } else {
                &STRATEGIES[..]
            };
            for strategy in strategies {
                // A walk has no air phase, so it only needs the straight variant.
                let turns: &[f64] = if strategy.jumps() {
                    &AIR_TURN_DEGREES
                } else {
                    &AIR_TURN_DEGREES[..1]
                };
                for (turn_index, turn) in turns.iter().enumerate() {
                    let key = (
                        node,
                        direction_index as u8,
                        strategy.index(),
                        turn_index as u8,
                    );
                    let resolved = if let Some(initial_state) = initial {
                        // Initial-state edges are not cacheable by Node alone:
                        // position and velocity change the simulated trajectory.
                        self.simulate_move_from_state(
                            node,
                            *direction,
                            *strategy,
                            *turn,
                            initial_state,
                        )
                    } else {
                        match self.move_cache.get(&key).copied() {
                            Some(value) => value,
                            None => {
                                let value = self.simulate_move(node, *direction, *strategy, *turn);
                                self.move_cache.insert(key, value);
                                value
                            }
                        }
                    };
                    if let Some(edge) = resolved {
                        edges.push(edge);
                    }
                }
            }
        }
        let mut truncated = false;
        if self.options.exact_jump_fallback {
            // `exact_edges` needs `&mut self` (standing queries are cached),
            // so the navigator-local cache is taken out for the call instead
            // of being borrowed a second time from `self`.
            let mut cache = std::mem::take(&mut self.jump_cache);
            let mut ignored = 0usize;
            truncated = self.exact_edges(
                node,
                initial,
                &mut edges,
                &mut exact,
                ExactPlan {
                    cache: &mut cache,
                    limit: EXACT_JUMP_CANDIDATES * 2,
                    config: crate::jump::JumpSearchConfig::default(),
                    skip: 0,
                },
                &mut ignored,
            );
            self.jump_cache = cache;
        }
        ((edges, exact), truncated)
    }

    /// Add edges found by searching the real input space.
    ///
    /// The strategy loop only produces jumps that happen to match a named
    /// pattern. Anything else - a curved jump, a delayed take-off, a strafe that
    /// catches a corner - is invisible to it and would be reported unreachable.
    /// This asks [`crate::jump::search_jump`] directly for nearby standing cells
    /// the strategy loop missed, and turns each found input sequence into an
    /// edge that the executor can replay.
    fn exact_edges(
        &mut self,
        node: Node,
        initial: Option<MovementState>,
        edges: &mut Vec<Edge>,
        exact: &mut Vec<(Node, Vec<crate::jump::InputTick>)>,
        plan: ExactPlan<'_>,
        attempted: &mut usize,
    ) -> bool {
        let ExactPlan {
            cache,
            limit,
            config,
            skip,
        } = plan;
        let radius = self.options.exact_jump_radius;
        let initial = initial.unwrap_or_else(|| {
            MovementState::new(self.start_position(node), [0.0, 0.0, 0.0], true)
        });
        let reached: std::collections::HashSet<Node> = edges.iter().map(|edge| edge.to).collect();
        let mut candidates: Vec<Node> = Vec::new();
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if dx == 0 && dz == 0 {
                    continue;
                }
                if dx.abs() > radius || dz.abs() > radius {
                    continue;
                }
                for dy in -2..=1 {
                    let candidate = Node::new(node.x + dx, node.y + dy, node.z + dz);
                    if reached.contains(&candidate) {
                        continue;
                    }
                    // Filter before the cap: the nearest cells are usually air,
                    // and letting them occupy the budget hides the real pad.
                    if self.is_standable(candidate) {
                        candidates.push(candidate);
                    }
                }
            }
        }
        // Nearest first, so a cheap local jump is found before a distant one and
        // the search can stop early on a small budget.
        candidates.sort_by_key(|candidate| candidate.distance_to(node).round() as i64);
        let mut searched = 0usize;
        for candidate in candidates.into_iter().skip(skip).take(limit) {
            // Counted before the deadline check so the caller's resume cursor
            // always advances, even when the slice ends here.
            *attempted += 1;
            // Always finish at least one candidate so the slice makes progress.
            if searched > 0
                && self
                    .slice_deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
            {
                return true;
            }
            if !self.is_standable(candidate) {
                continue;
            }
            let target = self.start_position(candidate);
            searched += 1;
            let solution =
                if initial.on_ground && initial.velocity.iter().all(|value| *value == 0.0) {
                    // A standing start is the common case and the only one the
                    // cache key can describe, so it goes through the memoised
                    // search; a moving start is simulated once and not shared.
                    cache
                        .get_or_search(self.view, self.table, initial.position, target, config)
                        .cloned()
                } else {
                    crate::jump::search_jump(
                        self.view,
                        self.table,
                        initial.position,
                        initial.velocity,
                        initial.on_ground,
                        target,
                        config,
                    )
                    .ok()
                };
            let Some(solution) = solution else {
                continue;
            };
            // The cost is the whole sequence, run-up included. The sequence is
            // replayed verbatim by the executor, so every tick of it is a tick
            // the player spends moving.
            let ticks = solution.ticks.len() as u32;
            edges.push(Edge {
                to: candidate,
                // The take-off heading is the heading the first tick held. For a
                // searched jump the sequence itself is authoritative, but the
                // field still has to be a real yaw so a fallback replay is sane.
                yaw: solution.ticks.first().map_or(0.0, |input| input.yaw),
                jump: solution.ticks.iter().any(|input| input.jump),
                sprint: solution.ticks.iter().any(|input| input.sprint),
                ticks,
                duration: ticks,
                // A searched jump can start with a run-up on the ground, but it
                // does leave the ground, so the arrival tolerance is the airborne
                // one. The executor still decides "arrived" from the real player
                // state, not from this flag.
                airborne: solution.ticks.iter().any(|input| input.jump),
                air_turn: 0.0,
                exact: true,
            });
            exact.push((candidate, solution.ticks));
        }
        false
    }

    /// Run a canonical cell-centre move for ordinary A* expansions.
    fn simulate_move(
        &mut self,
        from: Node,
        direction: (i32, i32),
        strategy: Strategy,
        air_turn: f64,
    ) -> Option<Edge> {
        let state = MovementState::new(self.start_position(from), [0.0, 0.0, 0.0], true);
        self.simulate_move_from_state(from, direction, strategy, air_turn, state)
    }

    /// Run one move from a supplied continuous kinematic state.
    fn simulate_move_from_state(
        &mut self,
        from: Node,
        direction: (i32, i32),
        strategy: Strategy,
        air_turn: f64,
        initial: MovementState,
    ) -> Option<Edge> {
        let start = initial.position;
        if !self.physics.free(start) {
            return None;
        }
        let target_x = f64::from(from.x + direction.0) + 0.5;
        let target_z = f64::from(from.z + direction.1) + 0.5;
        let yaw = yaw_towards_delta(target_x - start[0], target_z - start[2]);
        // A move that touches liquid needs room to sink, swim and climb out;
        // a dry move is a walk or a jump and is bounded much tighter.
        let starts_wet = self.physics.in_liquid(start);
        let max_ticks = if starts_wet {
            self.options.max_water_edge_ticks
        } else {
            self.options.max_edge_ticks
        };

        let mut position = start;
        let mut velocity = initial.velocity;
        let mut on_ground = initial.on_ground;
        if strategy.jumps() {
            // Named jump edges are verified from a horizontal rest state and
            // the executor applies the same reset at edge hand-off.
            velocity[0] = 0.0;
            velocity[2] = 0.0;
        }
        let mut ticks = 0u32;
        let mut in_water = false;
        let mut saw_air = !on_ground;
        let mut grounded_ticks = 0u32;
        let mut best_distance = {
            let dx = target_x - position[0];
            let dz = target_z - position[2];
            (dx * dx + dz * dz).sqrt()
        };
        let mut stall_ticks = 0u32;
        let mut jumped = false;
        // The same plan object the executor replays. See `MovePlan`. A non-zero
        // `air_turn` is a curving jump: take off along `yaw`, then hold the
        // turned heading once airborne.
        let mut plan = strategy.plan(yaw);
        if air_turn != 0.0 {
            plan.air_yaw = Some(yaw + air_turn);
        }

        while ticks < max_ticks {
            let in_liquid_now = self.physics.in_liquid(position);
            let input = plan.input_with_air(ticks, &mut jumped, in_liquid_now, saw_air);
            let tick = self.physics.tick(position, velocity, input);
            position = tick.position;
            velocity = tick.velocity;
            on_ground = tick.on_ground;
            in_water |= tick.in_liquid;
            if !on_ground {
                saw_air = true;
                grounded_ticks = 0;
            } else {
                grounded_ticks += 1;
            }
            ticks += 1;

            let remaining_x = target_x - position[0];
            let remaining_z = target_z - position[2];
            let distance = (remaining_x * remaining_x + remaining_z * remaining_z).sqrt();
            if distance < best_distance - 1.0e-4 {
                best_distance = distance;
                stall_ticks = 0;
            } else {
                stall_ticks = stall_ticks.saturating_add(1);
            }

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
                // A new live initial position can carry momentum opposite to
                // the requested heading. Do not confuse the first braking ticks
                // with a wall collision; require sustained lack of progress.
                if grounded_ticks >= 4
                    && stall_ticks >= INITIAL_MOVE_STALL_TICKS
                    && !strategy.jumps()
                {
                    return None;
                }
                // A dry jump that left the ground and came back down on the
                // starting cell hit a wall: it can never reach a new node, and
                // the final `landed == from` check rejects it anyway. Stop now
                // instead of burning the rest of the tick budget — a no-path
                // search retries blocked jumps across thousands of nodes, where
                // 40 ticks each adds up to tens of seconds. Liquid is exempt: a
                // swimmer bobs vertically and briefly re-enters its own cell
                // while crossing a channel.
                if saw_air && landed == from && !in_water && initial.on_ground {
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
            duration: ticks,
            airborne: saw_air,
            air_turn,
            exact: false,
        })
    }

    /// True when any cell a player standing at `node` occupies has not been
    /// received from the server yet. Unloaded terrain is treated as solid by the
    /// physics, which is safe, but it is not evidence that a route does not
    /// exist - only that this part of the world is not visible yet.
    pub fn node_unloaded(&self, node: Node) -> bool {
        self.view.block_state(node.x, node.y, node.z).is_none()
            || self.view.block_state(node.x, node.y + 1, node.z).is_none()
            || self.view.block_state(node.x, node.y - 1, node.z).is_none()
    }

    /// Record a frontier node whose neighbourhood contains terrain the client
    /// has not received. Re-expanding exactly these nodes is what lets a search
    /// resume from its breakpoint once those chunks arrive.
    fn note_unloaded_neighbours(&mut self, search: &mut PathSearch, node: Node) {
        let mut touched = false;
        for (dx, dz) in DIRECTIONS {
            for dy in -1..=2 {
                let x = node.x + dx;
                let y = node.y + dy;
                let z = node.z + dz;
                if self.view.block_state(x, y, z).is_none() {
                    touched = true;
                    if search.unloaded_probes.len() < 256
                        && !search.unloaded_probes.contains(&(x, y, z))
                    {
                        search.unloaded_probes.push((x, y, z));
                    }
                }
            }
        }
        if touched
            && search.unloaded_boundary.len() < 1024
            && !search.unloaded_boundary.contains(&node)
        {
            search.unloaded_boundary.push(node);
        }
    }

    /// Rebuild the missing-cell probe list from the frontier boundary. Needed
    /// after a re-root clears the probes: the boundary node's own neighbourhood
    /// is what must be watched for chunk arrival.
    fn refresh_unloaded_probes(&self, search: &mut PathSearch) {
        if !search.unloaded_probes.is_empty() {
            return;
        }
        for node in search.unloaded_boundary.clone() {
            for (dx, dz) in DIRECTIONS {
                for dy in -1..=2 {
                    let x = node.x + dx;
                    let y = node.y + dy;
                    let z = node.z + dz;
                    if self.view.block_state(x, y, z).is_none()
                        && search.unloaded_probes.len() < 256
                        && !search.unloaded_probes.contains(&(x, y, z))
                    {
                        search.unloaded_probes.push((x, y, z));
                    }
                }
            }
        }
    }

    /// Re-probe the cells that were missing. When any of them has arrived the
    /// boundary nodes go back into the open heap with their old costs, so the
    /// search continues from the breakpoint instead of starting over.
    fn reopen_unloaded_boundary(&mut self, search: &mut PathSearch) -> bool {
        let loaded = search
            .unloaded_probes
            .iter()
            .any(|(x, y, z)| self.view.block_state(*x, *y, *z).is_some());
        if !loaded {
            return false;
        }
        search.reopens = search.reopens.saturating_add(1);
        let boundary = std::mem::take(&mut search.unloaded_boundary);
        search.unloaded_probes.clear();
        let mut reopened = 0usize;
        for node in boundary {
            let Some(&cost) = search.cost_so_far.get(&node) else {
                continue;
            };
            let heuristic = if let Some((min_x, max_x, min_z, max_z)) = search.goal_bounds {
                self.heuristic_to_bounds(node, min_x, max_x, min_z, max_z)
            } else {
                self.heuristic(node, search.goal)
            };
            search.open.push(OpenEntry {
                estimated_total: cost.saturating_add(heuristic),
                cost,
                node,
            });
            reopened += 1;
        }
        // `expanded` stays a cumulative work counter: re-expanding the boundary
        // after the chunks arrive is real work and is charged to the budget.
        reopened > 0
    }

    /// Pick the next cell for an exact-input rescue. Rounds are bounded and
    /// one node is returned per slice, so the expensive search never sits
    /// inside a single 50ms tick more than its share.
    fn next_rescue(&self, search: &mut PathSearch) -> Option<(Node, usize)> {
        if let Some(pair) = search.rescue_pending.first().copied() {
            search.rescue_pending.remove(0);
            return Some(pair);
        }
        if search.rescues >= MAX_RESCUES {
            return None;
        }
        search.rescues = search.rescues.saturating_add(1);
        let mut nodes: Vec<Node> = search
            .cost_so_far
            .keys()
            .copied()
            .filter(|node| !search.rescued.contains(node))
            .collect();
        nodes.sort_by_key(|node| node.distance_to(search.goal).round() as i64);
        let pick: Vec<Node> = nodes.into_iter().take(RESCUE_CANDIDATES).collect();
        for node in &pick {
            search.rescued.insert(*node);
        }
        search.rescue_pending = pick.into_iter().map(|node| (node, 0)).collect();
        let pair = search.rescue_pending.first().copied()?;
        search.rescue_pending.remove(0);
        Some(pair)
    }

    /// Report a fully loaded frontier that ran dry, naming the cell closest to
    /// the goal. That cell is the breakpoint: the jump leaving it is the one
    /// the strategy table failed to generate.
    fn frontier_failure(&self, search: &PathSearch) -> PathError {
        let goal = search.goal;
        let mut nearest = search.start;
        let mut distance_sq = u64::MAX;
        for node in search.cost_so_far.keys() {
            let dx = (node.x - goal.x) as i64;
            let dy = (node.y - goal.y) as i64;
            let dz = (node.z - goal.z) as i64;
            let d = (dx * dx + dy * dy + dz * dz) as u64;
            if d < distance_sq {
                distance_sq = d;
                nearest = *node;
            }
        }
        PathError::FrontierExhausted {
            expanded: search.expanded,
            budget: search.budget,
            nearest,
            distance_sq,
            rescues: search.rescues,
        }
    }

    /// Describe an empty heap that is delimited by chunks the client never
    /// received. Keeping this separate from `NoPath` matters: one says the
    /// physics graph was exhausted, the other says the world model was blind.
    fn unloaded_failure(&self, search: &PathSearch) -> PathError {
        PathError::UnloadedBoundary {
            expanded: search.expanded,
            boundary: search.unloaded_boundary.len(),
            wait_slices: search.wait_slices,
            reopens: search.reopens,
            sample: search.unloaded_boundary.iter().take(6).copied().collect(),
        }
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

fn yaw_towards_delta(dx: f64, dz: f64) -> f64 {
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

// Persistent-frontier rescue keeps its exact-jump cache alongside the open heap.
