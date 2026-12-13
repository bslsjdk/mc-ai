//! Driving a bot to a destination: plan, walk, notice, replan.
//!
//! [`crate::astar`] answers "is there a route" and [`crate::exec`] answers "what do
//! I send this tick". Neither answers the question a caller actually has, which is
//! "get me to this block and tell me when I am there, or tell me why you cannot".
//! That is this module, and the reason it is a state machine rather than a loop is
//! that every one of its transitions is something that happens in a live game:
//!
//! * the plan is made once and then walked;
//! * a stuck edge means the world is not what the plan assumed — replan;
//! * a server correction means the plan was made from a position the player is no
//!   longer at — replan;
//! * replanning can fail, and repeated replanning can mean the destination is not
//!   actually reachable — give up with a reason instead of spinning.
//!
//! The replan budget is the important part. A bot that replans without a bound is
//! indistinguishable from a bot that is stuck, except it burns CPU: every tick it
//! produces a fresh plausible-looking plan that it immediately abandons. So the
//! budget is explicit, and exhausting it is a reported outcome.
//!
//! Like [`crate::exec`], the world is passed per call rather than borrowed for the
//! pilot's lifetime. A live session actor must be able to apply block updates
//! between ticks, and holding a borrow would make that impossible.

use crate::astar::{NavOptions, Navigator, Node, PathError, PathSearch, SearchProgress};
use crate::blocks::BlockTable;
use crate::exec::{Executor, ExecutorConfig, MoveTick, Step};
use crate::world::BlockView;

/// Total expansions allowed for one route before it is reported unreachable.
const DEFAULT_PILOT_NODE_BUDGET: usize = 8_192;
/// Keep each client tick's synchronous A* work small enough for packet handling.
const DEFAULT_PILOT_EXPANSIONS_PER_TICK: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlanStatus {
    Pending,
    Ready,
    Failed,
}

/// How the pilot behaves. The defaults walk a 20 tps server without surprises.
#[derive(Debug, Clone)]
pub struct PilotConfig {
    /// How many times a route may be replanned before the pilot gives up.
    pub max_replans: u32,
    /// Radius, in blocks, for snapping the goal onto a standable cell.
    ///
    /// Callers routinely ask for the block *above* the one to stand on, or for a
    /// block that is inside a wall by accident. Snapping turns that into a nearby
    /// legal cell rather than a `GoalNotStanding` error. Zero disables it.
    pub goal_snap_radius: i32,
    /// Forwarded to the planner.
    pub nav: NavOptions,
    /// Maximum fresh A* nodes expanded by one call to Pilot::step.
    pub planning_expansions_per_tick: usize,
    /// Forwarded to the executor.
    pub exec: ExecutorConfig,
}

impl Default for PilotConfig {
    fn default() -> Self {
        // The total search may span many ticks, but each tick only expands a
        // small batch so world/network processing remains responsive.
        let mut nav = NavOptions::default();
        nav.node_budget = nav.node_budget.min(DEFAULT_PILOT_NODE_BUDGET);
        Self {
            max_replans: 8,
            goal_snap_radius: 2,
            nav,
            planning_expansions_per_tick: DEFAULT_PILOT_EXPANSIONS_PER_TICK,
            exec: ExecutorConfig::default(),
        }
    }
}

/// Why the pilot stopped trying.
#[derive(Debug, Clone, PartialEq)]
pub enum PilotError {
    /// The goal could not be reached from here, with the planner's own reason.
    NoPath(PathError),
    /// The replan budget ran out. The node is where the player was last seen.
    GaveUp { at: Node, replans: u32 },
}

impl std::fmt::Display for PilotError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoPath(error) => write!(formatter, "{error}"),
            Self::GaveUp { at, replans } => write!(
                formatter,
                "gave up at ({}, {}, {}) after {replans} replans",
                at.x, at.y, at.z
            ),
        }
    }
}

impl std::error::Error for PilotError {}

/// What the caller should do after one [`Pilot::step`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PilotStep {
    /// Send this movement for this tick.
    Move(MoveTick),
    /// Planning is continuing; the caller sends nothing this tick.
    Planning,
    /// A route edge was completed; the caller sends nothing this tick.
    EdgeDone,
    /// The goal was reached.
    Arrived(Node),
    /// The pilot stopped. It will not resume; drop it and report.
    Failed,
}

/// Counters worth showing in a log line when something goes wrong.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PilotStats {
    /// Routes planned, including the first one.
    pub plans: u32,
    /// Replans triggered by a stuck edge or a correction.
    pub replans: u32,
    /// Edges completed.
    pub edges: u32,
    /// Ticks spent moving.
    pub ticks: u32,
}

/// Walks a player to a goal, replanning when the world disagrees.
pub struct Pilot {
    config: PilotConfig,
    goal: Option<Node>,
    /// Alternative legal destinations for region goals such as mining reach.
    goal_candidates: Option<Vec<Node>>,
    /// Actual destination selected by A* after a single- or multi-goal search.
    resolved_goal: Option<Node>,
    executor: Option<Executor>,
    /// A* frontier retained between ticks while the route is being planned.
    search: Option<PathSearch>,
    /// Set when the player is already standing on the goal, so there is no route to
    /// walk and no executor to drive.
    done: Option<Node>,
    error: Option<PilotError>,
    stats: PilotStats,
    /// Last caller-supplied player position, used to estimate observed velocity
    /// when the host does not expose a velocity sample directly.
    last_position: Option<[f64; 3]>,
}

impl Pilot {
    pub fn new(config: PilotConfig) -> Self {
        Self {
            config,
            goal: None,
            goal_candidates: None,
            resolved_goal: None,
            executor: None,
            search: None,
            done: None,
            error: None,
            stats: PilotStats::default(),
            last_position: None,
        }
    }

    /// Aim at `goal`. Any route in progress is discarded.
    ///
    /// The goal is snapped lazily on the first step, because snapping needs a
    /// `Navigator` and that needs the caller's current position to be meaningful:
    /// a goal that is unreachable from here may be reachable from a nearby cell.
    pub fn set_goal(&mut self, goal: Node) {
        self.goal = Some(goal);
        self.goal_candidates = None;
        self.resolved_goal = None;
        self.executor = None;
        self.search = None;
        self.done = None;
        self.error = None;
        self.stats = PilotStats::default();
        self.last_position = None;
    }

    /// Request the cheapest reachable member of a goal set.
    /// Returns false for an empty set and leaves the current task unchanged.
    pub fn set_goal_candidates(&mut self, goals: Vec<Node>) -> bool {
        let Some(first) = goals.first().copied() else {
            return false;
        };
        self.goal = Some(first);
        self.goal_candidates = Some(goals);
        self.resolved_goal = None;
        self.executor = None;
        self.search = None;
        self.done = None;
        self.error = None;
        self.stats = PilotStats::default();
        self.last_position = None;
        true
    }

    pub fn goal(&self) -> Option<Node> {
        self.resolved_goal.or(self.goal)
    }

    /// The destination selected by a completed A* search, if one is available.
    pub fn resolved_goal(&self) -> Option<Node> {
        self.resolved_goal
    }

    pub fn stats(&self) -> PilotStats {
        self.stats
    }

    /// Number of A* nodes expanded in the current incremental search.
    pub fn planning_expanded(&self) -> Option<usize> {
        self.search.as_ref().map(PathSearch::expanded)
    }

    /// Why the pilot stopped, once it has.
    pub fn error(&self) -> Option<&PilotError> {
        self.error.as_ref()
    }

    /// True when the pilot has stopped for good.
    pub const fn is_failed(&self) -> bool {
        self.error.is_some()
    }

    /// Throw away the current route and plan again from the next position given.
    ///
    /// Called by the caller after a server correction, or by [`Self::step`] when the
    /// executor reports being stuck. Exposed because a correction is information the
    /// pilot cannot see: only the caller knows the server disagreed.
    pub fn invalidate(&mut self) {
        self.executor = None;
        self.search = None;
        self.resolved_goal = None;
        self.done = None;
        // A teleport/correction is not player velocity. Start a new observation
        // window so the next sample cannot turn a position jump into a velocity.
        self.last_position = None;
    }

    /// Advance one tick from the caller's authoritative position.
    ///
    /// `position` and `on_ground` come from the client, not from the executor's own
    /// simulation: the client owns the truth, and a plan made from a simulation that
    /// has drifted is a plan for a different world.
    pub fn step<V: BlockView + ?Sized>(
        &mut self,
        world: &V,
        table: &BlockTable,
        position: [f64; 3],
        on_ground: bool,
    ) -> PilotStep {
        if self.error.is_some() {
            return PilotStep::Failed;
        }
        if let Some(at) = self.done {
            return PilotStep::Arrived(at);
        }
        let Some(goal) = self.goal else {
            return PilotStep::Arrived(node_at(position));
        };

        // This API receives the caller's latest player position every tick. Use
        // consecutive observations as a velocity estimate and resync the executor
        // before it predicts the next input. The executor can therefore notice a
        // server/client that did not move, rather than reaching its goal on paper.
        let previous_position = self.last_position;
        let current_node = node_at(position);
        let moved_while_planning = self.search.as_ref().is_some_and(|search| {
            let start = search.start();
            let changed_cell =
                on_ground && (current_node.x != start.x || current_node.z != start.z);
            let moved_between_ticks = previous_position.is_some_and(|previous| {
                let dx = position[0] - previous[0];
                let dz = position[2] - previous[2];
                dx.mul_add(dx, dz * dz) > 0.0625
            });
            changed_cell || moved_between_ticks
        });
        if moved_while_planning {
            // A knockback or correction invalidates the frontier's start node.
            self.search = None;
        }
        let velocity = self
            .last_position
            .map(|previous| {
                [
                    position[0] - previous[0],
                    position[1] - previous[1],
                    position[2] - previous[2],
                ]
            })
            .unwrap_or([0.0, 0.0, 0.0]);
        self.last_position = Some(position);

        if self.executor.is_none() {
            match self.plan(world, table, position, goal, on_ground) {
                PlanStatus::Pending => return PilotStep::Planning,
                PlanStatus::Failed => return PilotStep::Failed,
                PlanStatus::Ready => {}
            }
        }
        if let Some(at) = self.done {
            return PilotStep::Arrived(at);
        }

        let Some(executor) = self.executor.as_mut() else {
            return PilotStep::Failed;
        };
        executor.sync_authoritative_state(position, velocity, on_ground);

        // A newly replanned route may itself be immediately blocked (for example,
        // the start cell became invalid while a packet was in flight). Process
        // another bounded replan in this same call instead of reporting a fake
        // EdgeDone or leaving an executor with no active edge behind.
        loop {
            let result = match self.executor.as_mut() {
                Some(executor) => executor.step(world, table),
                None => return PilotStep::Failed,
            };
            match result {
                Step::Move(tick) => {
                    self.stats.ticks = self.stats.ticks.saturating_add(1);
                    return PilotStep::Move(tick);
                }
                Step::EdgeDone { .. } => {
                    self.stats.edges = self.stats.edges.saturating_add(1);
                    return PilotStep::EdgeDone;
                }
                Step::Arrived { at } => {
                    self.executor = None;
                    self.done = Some(at);
                    return PilotStep::Arrived(at);
                }
                Step::Stuck { at, .. } => {
                    self.executor = None;
                    self.search = None;
                    self.stats.replans = self.stats.replans.saturating_add(1);
                    if self.stats.replans > self.config.max_replans {
                        self.error = Some(PilotError::GaveUp {
                            at,
                            replans: self.stats.replans,
                        });
                        return PilotStep::Failed;
                    }
                    match self.plan(world, table, position, goal, on_ground) {
                        PlanStatus::Pending => return PilotStep::Planning,
                        PlanStatus::Failed => return PilotStep::Failed,
                        PlanStatus::Ready => {}
                    }
                    if let Some(at) = self.done {
                        return PilotStep::Arrived(at);
                    }
                    let Some(executor) = self.executor.as_mut() else {
                        return PilotStep::Failed;
                    };
                    executor.sync_authoritative_state(position, velocity, on_ground);
                }
            }
        }
    }

    /// Plan from `position` to `goal`, storing the executor.
    ///
    /// `on_ground` is the caller's real state and is passed straight through to the
    /// executor: a route can start mid-fall (the planner settles such a start), and
    /// claiming the player is grounded would make the first tick's friction wrong.
    ///
    /// Returns Ready when there is now something to drive, Pending when the
    /// persistent A* frontier needs another tick, or Failed when no route exists.
    /// A route with no edges sets the done marker so the caller reports Arrived
    /// rather than interpreting the missing executor as a failure.
    fn plan<V: BlockView + ?Sized>(
        &mut self,
        world: &V,
        table: &BlockTable,
        position: [f64; 3],
        goal: Node,
        on_ground: bool,
    ) -> PlanStatus {
        let start = node_at(position);
        let mut navigator = Navigator::with_options(world, table, self.config.nav.clone());

        if self.search.is_none() {
            let search_result = if let Some(candidates) = self.goal_candidates.as_ref() {
                navigator.begin_path_search_to_any(start, candidates)
            } else {
                // Snap a single goal before planning, and not the start: a goal
                // one block off is a caller convenience, while an invalid start
                // is a real problem and must be reported by the planner.
                let resolved_goal = if self.config.goal_snap_radius > 0 {
                    match navigator.snap_to_standing(goal, self.config.goal_snap_radius) {
                        Some(snapped) => snapped,
                        None => {
                            self.error =
                                Some(PilotError::NoPath(PathError::GoalNotStanding(goal)));
                            return PlanStatus::Failed;
                        }
                    }
                } else {
                    goal
                };
                navigator.begin_path_search(start, resolved_goal)
            };
            match search_result {
                Ok(search) => self.search = Some(search),
                Err(error) => {
                    self.error = Some(PilotError::NoPath(error));
                    return PlanStatus::Failed;
                }
            }
        }

        let progress = {
            let Some(search) = self.search.as_mut() else {
                self.error = Some(PilotError::NoPath(PathError::GoalNotStanding(goal)));
                return PlanStatus::Failed;
            };
            navigator.advance_path_search(search, self.config.planning_expansions_per_tick)
        };
        match progress {
            SearchProgress::Pending { .. } => PlanStatus::Pending,
            SearchProgress::Complete(path) => {
                self.search = None;
                let reached = path.goal().unwrap_or(goal);
                self.resolved_goal = Some(reached);
                if path.edges.is_empty() {
                    self.done = Some(reached);
                    self.executor = None;
                    return PlanStatus::Ready;
                }
                self.executor = Some(Executor::start(
                    self.config.exec.clone(),
                    path,
                    position,
                    on_ground,
                ));
                self.stats.plans = self.stats.plans.saturating_add(1);
                PlanStatus::Ready
            }
            SearchProgress::Failed(error) => {
                self.search = None;
                self.error = Some(PilotError::NoPath(error));
                PlanStatus::Failed
            }
        }
    }
}

fn node_at(position: [f64; 3]) -> Node {
    Node::new(
        position[0].floor() as i32,
        position[1].floor() as i32,
        position[2].floor() as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_PILOT_EXPANSIONS_PER_TICK, DEFAULT_PILOT_NODE_BUDGET, PilotConfig};

    #[test]
    fn pilot_search_has_a_total_budget_and_a_small_per_tick_batch() {
        let config = PilotConfig::default();
        assert_eq!(config.nav.node_budget, DEFAULT_PILOT_NODE_BUDGET);
        assert!(config.nav.node_budget < 40_000);
        assert_eq!(
            config.planning_expansions_per_tick,
            DEFAULT_PILOT_EXPANSIONS_PER_TICK
        );
        assert!(config.planning_expansions_per_tick <= 8);
    }
}
