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

use crate::astar::{
    MovementState, NavOptions, Navigator, Node, PathError, PathSearch, SearchProgress,
};
use crate::blocks::BlockTable;
use crate::exec::{Executor, ExecutorConfig, MoveTick, Step};
use crate::physics::Physics;
use crate::world::BlockView;

/// Bound the amount of A* work performed in one 20 tps client update.
const DEFAULT_PILOT_EXPANSIONS_PER_TICK: usize = 4;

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
    /// Forwarded to the executor.
    pub exec: ExecutorConfig,
}

impl Default for PilotConfig {
    fn default() -> Self {
        Self {
            max_replans: 8,
            goal_snap_radius: 2,
            nav: NavOptions::default(),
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
    /// A route was completed; the caller sends nothing this tick.
    EdgeDone,
    /// The goal was reached.
    Arrived(Node),
    /// No directional plan is available this tick, but the task is still active.
    ///
    /// A planner that runs inside the tick loop has a wall-clock budget, so it
    /// can run out of time before it finishes. That is not a verdict about the
    /// world. When `needs_settling_tick` is true, the caller must send one
    /// neutral movement sample so gravity can produce the authoritative landing
    /// sample; otherwise it should send nothing and retry on the next tick.
    Retrying,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlanStatus {
    Ready,
    Pending,
    Failed,
}

/// Walks a player to a goal, replanning when the world disagrees.
pub struct Pilot {
    config: PilotConfig,
    goal: Option<Node>,
    /// Alternative legal destinations for region goals such as mining reach.
    goal_candidates: Option<Vec<Node>>,
    /// The actual goal selected by a completed single- or multi-goal search.
    resolved_goal: Option<Node>,
    /// A* frontier retained between ticks instead of restarting after a timeout.
    search: Option<PathSearch>,
    executor: Option<Executor>,
    /// Set when the player is already standing on the goal, so there is no route to
    /// walk and no executor to drive.
    done: Option<Node>,
    /// The player occupies the goal cell but has not landed; the host must
    /// advance one neutral physics tick rather than waiting for a packet that
    /// can never arrive on its own.
    settling: bool,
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
            search: None,
            executor: None,
            done: None,
            settling: false,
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
        self.search = None;
        self.executor = None;
        self.done = None;
        self.settling = false;
        self.error = None;
        self.stats = PilotStats::default();
        self.last_position = None;
    }

    /// Request the cheapest reachable member of a set of legal standing goals.
    /// Returns false for an empty set and leaves the current task unchanged.
    pub fn set_goal_candidates(&mut self, goals: Vec<Node>) -> bool {
        let Some(first) = goals.first().copied() else {
            return false;
        };
        self.goal = Some(first);
        self.goal_candidates = Some(goals);
        self.resolved_goal = None;
        self.search = None;
        self.executor = None;
        self.done = None;
        self.error = None;
        self.stats = PilotStats::default();
        self.last_position = None;
        true
    }

    pub fn goal(&self) -> Option<Node> {
        self.resolved_goal.or(self.goal)
    }

    /// The destination selected by A* once a route has been completed.
    pub fn resolved_goal(&self) -> Option<Node> {
        self.resolved_goal
    }

    /// Number of nodes expanded by the current persistent search.
    pub fn planning_expanded(&self) -> Option<usize> {
        self.search.as_ref().map(PathSearch::expanded)
    }

    /// True when the pilot is inside its goal cell while still airborne.
    ///
    /// The caller must send one neutral movement sample per tick until the
    /// authoritative pose is supported. Returning `Retrying` without this
    /// signal would deadlock clients that only advance player gravity when they
    /// submit movement packets.
    pub fn needs_settling_tick(&self) -> bool {
        self.settling
    }

    pub fn stats(&self) -> PilotStats {
        self.stats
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
        self.settling = false;
        // A teleport/correction is not player velocity. Start a new observation
        // window so the next sample cannot turn a position jump into a velocity.
        self.last_position = None;
    }

    /// Advance one tick using the caller's authoritative position.
    ///
    /// Compatibility entry point for callers that do not expose velocity. It
    /// estimates per-tick displacement from consecutive observed positions.
    pub fn step<V: BlockView + ?Sized>(
        &mut self,
        world: &V,
        table: &BlockTable,
        position: [f64; 3],
        on_ground: bool,
    ) -> PilotStep {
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
        self.step_with_velocity(world, table, position, velocity, on_ground)
    }

    /// Advance one tick with the live player's continuous position and velocity.
    ///
    /// Supplying velocity lets the planner simulate the first edge under the
    /// same initial condition that the executor will receive. The rest of the
    /// A* search remains cell-bounded.
    pub fn step_with_velocity<V: BlockView + ?Sized>(
        &mut self,
        world: &V,
        table: &BlockTable,
        position: [f64; 3],
        velocity: [f64; 3],
        on_ground: bool,
    ) -> PilotStep {
        self.settling = false;
        if self.error.is_some() {
            return PilotStep::Failed;
        }
        if let Some(at) = self.done {
            return PilotStep::Arrived(at);
        }
        let Some(goal) = self.goal else {
            return PilotStep::Arrived(node_at(position));
        };

        self.last_position = Some(position);

        // An airborne player can be inside a goal cell during a descending jump.
        // Wait for the landing sample; there is no second cell node for A* to
        // expand until the player leaves that cell.
        let physics = Physics::new(world, table);
        let grounded = on_ground || physics.supported(position);
        let in_liquid = physics.in_liquid(position);
        let current_node = node_at(position);
        let is_goal_cell = self
            .goal_candidates
            .as_ref()
            .map_or(current_node == goal, |goals| goals.contains(&current_node));
        if is_goal_cell {
            if !grounded && !in_liquid {
                self.settling = true;
                return PilotStep::Retrying;
            }
            // The player is already at a physically occupied, supported goal
            // cell. Do not snap it or start A*: the authoritative pose itself
            // proves arrival, even if a generic goal-snap query would select a
            // neighbouring surface with a different feet height.
            self.search = None;
            self.executor = None;
            self.goal = Some(current_node);
            self.resolved_goal = Some(current_node);
            self.done = Some(current_node);
            return PilotStep::Arrived(current_node);
        }

        // A server position correction acknowledges the corrected position with
        // onGround=false. That flag alone is not proof that the player is falling:
        // the feet may already be exactly supported by a loaded floor. Resolve
        // this boundary case from the same collision geometry used by movement
        // physics, so the planner and executor agree about the first grounded tick.
        let initial = MovementState::new(position, velocity, grounded);

        if self.executor.is_none() {
            match self.plan(world, table, initial, goal) {
                PlanStatus::Ready => {}
                PlanStatus::Pending => return PilotStep::Retrying,
                PlanStatus::Failed => return PilotStep::Failed,
            }
        }
        if let Some(at) = self.done {
            return PilotStep::Arrived(at);
        }

        let Some(executor) = self.executor.as_mut() else {
            return PilotStep::Failed;
        };
        executor.sync_authoritative_state(position, velocity, grounded);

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
                    self.stats.replans = self.stats.replans.saturating_add(1);
                    if self.stats.replans > self.config.max_replans {
                        self.error = Some(PilotError::GaveUp {
                            at,
                            replans: self.stats.replans,
                        });
                        return PilotStep::Failed;
                    }
                    match self.plan(world, table, initial, goal) {
                        PlanStatus::Ready => {}
                        PlanStatus::Pending => return PilotStep::Retrying,
                        PlanStatus::Failed => return PilotStep::Failed,
                    }
                    if let Some(at) = self.done {
                        return PilotStep::Arrived(at);
                    }
                    let Some(executor) = self.executor.as_mut() else {
                        return PilotStep::Failed;
                    };
                    executor.sync_authoritative_state(position, velocity, grounded);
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
    /// Returns `true` when there is now something to drive: either an executor, or
    /// the `done` marker when the player is already standing on the goal. That
    /// second case is why `done` exists — a route with no edges must read as
    /// "arrived", not as "no executor, therefore failure".
    /// Start or advance the persistent search, then create the executor.
    ///
    /// Each call expands a small bounded batch. The frontier survives between
    /// calls, so a slow plan makes progress instead of restarting from node zero.
    fn plan<V: BlockView + ?Sized>(
        &mut self,
        world: &V,
        table: &BlockTable,
        initial: MovementState,
        goal: Node,
    ) -> PlanStatus {
        let mut navigator = Navigator::with_options(world, table, self.config.nav.clone());

        if self.search.is_none() {
            let started = if let Some(candidates) = self.goal_candidates.as_ref() {
                navigator.begin_path_search_to_any_from_state(initial, candidates)
            } else {
                // Snap a single goal lazily, but preserve the player's continuous
                // starting position and velocity for the first edge.
                let resolved_goal = if self.config.goal_snap_radius > 0 {
                    match navigator.snap_to_standing(goal, self.config.goal_snap_radius) {
                        Some(snapped) => snapped,
                        None => {
                            self.error = Some(PilotError::NoPath(PathError::GoalNotStanding(goal)));
                            return PlanStatus::Failed;
                        }
                    }
                } else {
                    goal
                };
                navigator.begin_path_search_from_state(initial, resolved_goal)
            };
            match started {
                Ok(search) => self.search = Some(search),
                Err(PathError::TimedOut { .. }) => return PlanStatus::Pending,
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
            navigator.advance_path_search(search, DEFAULT_PILOT_EXPANSIONS_PER_TICK)
        };

        match progress {
            SearchProgress::Pending { .. } => PlanStatus::Pending,
            SearchProgress::Complete(path) => {
                self.search = None;
                let reached = path.goal().unwrap_or(goal);
                self.goal = Some(reached);
                self.resolved_goal = Some(reached);
                self.goal_candidates = None;
                if path.edges.is_empty() {
                    self.done = Some(reached);
                    self.executor = None;
                    return PlanStatus::Ready;
                }
                self.executor = Some(Executor::start(
                    self.config.exec.clone(),
                    path,
                    initial.position,
                    initial.on_ground,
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
