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
/// Consecutive verified prefixes allowed to end no closer to the goal. A
/// detour is legitimate on a parkour course; a run of them is an orbit.
const MAX_PREFIX_REGRESSIONS: u32 = 3;

/// How the pilot behaves. The defaults walk a 20 tps server without surprises.
#[derive(Debug, Clone)]
pub struct PilotConfig {
    /// How many times a route may be replanned before the pilot gives up.
    pub max_replans: u32,
    /// Start walking the already-verified prefix of a route while A* is still
    /// expanding the frontier. Off by default so a pure plan-then-walk caller
    /// keeps its original tick shape; long routes turn it on.
    pub walk_while_planning: bool,
    /// A* nodes expanded per client tick while planning.
    ///
    /// The frontier lives on the Pilot, so a long route is computed across
    /// many ticks instead of blocking one. Raise it for parkour searches; the
    /// wall-clock budget still bounds the time spent inside a single tick.
    pub expansions_per_tick: usize,
    /// Radius, in blocks, for snapping the goal onto a standable cell.
    ///
    /// Callers routinely ask for the block *above* the one to stand on, or for a
    /// block that is inside a wall by accident. Snapping turns that into a nearby
    /// legal cell rather than a `GoalNotStanding` error. Zero disables it.
    pub goal_snap_radius: i32,
    /// Consecutive ticks the player may be unfit to root an A* search before
    /// the pilot gives up. An invalid live pose (embedded in a block, touching
    /// a hazard) is a temporary condition, not a verdict about reachability:
    /// the search must wait for a legal landing sample instead of failing.
    pub max_unrootable_ticks: u32,
    /// Forwarded to the planner.
    pub nav: NavOptions,
    /// Forwarded to the executor.
    pub exec: ExecutorConfig,
}

impl Default for PilotConfig {
    fn default() -> Self {
        Self {
            max_replans: 64,
            walk_while_planning: false,
            expansions_per_tick: DEFAULT_PILOT_EXPANSIONS_PER_TICK,
            goal_snap_radius: 2,
            max_unrootable_ticks: 60,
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
    /// The live pose never became a legal A* root within the wait budget.
    /// Distinct from `NoPath`: the world was never searched from a valid start.
    NoStandableStart { at: Node, ticks: u32 },
    /// The pilot waited for a usable plan or a legal root for too long without
    /// any executor to drive. Neither a reachability verdict nor a replan cap.
    NoProgress { at: Node, ticks: u32 },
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
            Self::NoStandableStart { at, ticks } => write!(
                formatter,
                "no standable start at ({}, {}, {}) after {ticks} ticks",
                at.x, at.y, at.z
            ),
            Self::NoProgress { at, ticks } => write!(
                formatter,
                "no progress at ({}, {}, {}) after {ticks} waiting ticks",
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
    /// True while the executor is walking the verified prefix of a plan whose
    /// frontier is still being expanded. The goal has not been reached yet:
    /// when the prefix ends the pilot continues from the node it stands on.
    planning_prefix: bool,
    /// A finished route rooted at the node the current verified prefix started
    /// at. When the prefix ends its un-walked suffix is reused instead of the
    /// whole search being redone.
    completed_route: Option<crate::astar::Path>,
    /// Consecutive ticks whose pose could not root a search.
    unrootable_ticks: u32,
    /// Consecutive planning slices that produced no prefix worth walking.
    stalled_ticks: u32,
    /// Node count of the previous slice, to tell a slow-but-live frontier from
    /// a genuine stall. A 200k-node search legitimately needs many ticks.
    last_expanded: usize,
    /// Consecutive verified prefixes whose end is not closer to the goal.
    prefix_regressions: u32,
    /// A route planned synchronously before the first tick. Expensive exact
    /// jump searches cannot run inside the 50 ms tick loop, so a caller with a
    /// whole HTTP request's worth of time hands the finished path in here.
    preplanned: Option<crate::astar::Path>,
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
            planning_prefix: false,
            completed_route: None,
            unrootable_ticks: 0,
            stalled_ticks: 0,
            last_expanded: 0,
            prefix_regressions: 0,
            preplanned: None,
        }
    }

    /// Supply a route planned outside the tick loop. Consumed on the first
    /// `plan` call; the pilot's normal search, replanning and world-correction
    /// behaviour is otherwise untouched.
    pub fn set_preplanned(&mut self, path: crate::astar::Path) {
        self.preplanned = Some(path);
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
        self.planning_prefix = false;
        self.completed_route = None;
        self.unrootable_ticks = 0;
        self.stalled_ticks = 0;
        self.last_expanded = 0;
        self.prefix_regressions = 0;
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
        self.planning_prefix = false;
        self.completed_route = None;
        self.unrootable_ticks = 0;
        self.stalled_ticks = 0;
        self.last_expanded = 0;
        self.prefix_regressions = 0;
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
        self.planning_prefix = false;
        self.completed_route = None;
        self.unrootable_ticks = 0;
        self.stalled_ticks = 0;
        self.last_expanded = 0;
        self.prefix_regressions = 0;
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
                // Pending with no executor means nothing is verified yet: wait
                // for the next tick. Pending with an executor means a verified
                // prefix is ready to walk while the frontier keeps expanding.
                PlanStatus::Pending => {
                    if self.executor.is_none() {
                        return PilotStep::Retrying;
                    }
                }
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

        // Plan while walking: the frontier keeps expanding on every tick the
        // verified prefix is being executed, so the rest of the route is ready
        // (or nearly ready) when the prefix ends.
        if self.search.is_some() && self.config.walk_while_planning {
            let expansions = self.config.expansions_per_tick.max(1);
            let nav_options = self.config.nav.clone();
            let progress = {
                let mut navigator = Navigator::with_options(world, table, nav_options);
                match self.search.as_mut() {
                    Some(search) => navigator.advance_path_search(search, expansions),
                    None => SearchProgress::Pending { expanded: 0 },
                }
            };
            match progress {
                SearchProgress::Complete(path) => {
                    // Rooted at the node the prefix started from. Keep it: the
                    // un-walked suffix is taken when the prefix ends.
                    self.search = None;
                    if let Some(reached) = path.goal() {
                        self.goal = Some(reached);
                        self.resolved_goal = Some(reached);
                    }
                    self.stats.plans = self.stats.plans.saturating_add(1);
                    self.completed_route = Some(path);
                }
                SearchProgress::Failed(_) => {
                    // The frontier found nothing from the old root. Keep walking
                    // the verified prefix; a fresh search starts from where it
                    // lands instead of restarting from here.
                    self.search = None;
                }
                SearchProgress::Pending { .. } => {}
            }
        }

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
                    if (self.planning_prefix
                        || self.search.is_some()
                        || self.completed_route.is_some())
                        && self.goal != Some(at)
                    {
                        // End of a verified prefix, not the goal. Continue from
                        // the breakpoint: reuse the un-walked suffix when the
                        // route is known, otherwise re-root the live frontier at
                        // the node actually reached.
                        let mut continued = false;
                        let now = MovementState::new(position, velocity, grounded);
                        if let Some(route) = self.completed_route.take()
                            && let Some(suffix) = route.suffix_from(at)
                        {
                            self.executor = Some(Executor::start(
                                self.config.exec.clone(),
                                suffix,
                                position,
                                grounded,
                            ));
                            self.planning_prefix = false;
                            continued = true;
                        }
                        if !continued {
                            let rerooted =
                                self.search.as_mut().is_some_and(|search| search.reroot(at));
                            if !rerooted {
                                self.search = None;
                                match self.plan(world, table, now, goal) {
                                    PlanStatus::Ready => {
                                        continued = true;
                                    }
                                    PlanStatus::Pending => {
                                        // plan() may have adopted a fresh prefix;
                                        // otherwise there is nothing to walk yet.
                                        if self.executor.is_none() {
                                            return PilotStep::Retrying;
                                        }
                                        continued = true;
                                    }
                                    PlanStatus::Failed => return PilotStep::Failed,
                                }
                            } else {
                                continued = true;
                            }
                        }
                        if continued {
                            if let Some(next) = self.executor.as_mut() {
                                next.sync_authoritative_state(position, velocity, grounded);
                                continue;
                            }
                            return PilotStep::Retrying;
                        }
                        return PilotStep::Retrying;
                    }
                    self.planning_prefix = false;
                    self.done = Some(at);
                    return PilotStep::Arrived(at);
                }
                Step::Stuck { at, .. } => {
                    self.executor = None;
                    // The route the stuck edge belonged to is no longer valid
                    // from where the player actually is: drop the frontier too
                    // and plan again from the live pose.
                    self.search = None;
                    self.completed_route = None;
                    self.planning_prefix = false;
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
                        PlanStatus::Pending => {
                            if self.executor.is_none() {
                                return PilotStep::Retrying;
                            }
                        }
                        PlanStatus::Failed => return PilotStep::Failed,
                    }
                    if let Some(at) = self.done {
                        return PilotStep::Arrived(at);
                    }
                    let Some(executor) = self.executor.as_mut() else {
                        return PilotStep::Retrying;
                    };
                    executor.sync_authoritative_state(position, velocity, grounded);
                }
            }
        }
    }

    /// Bound every "nothing to drive yet" wait. A pilot that waits forever is
    /// indistinguishable from a stuck one except that it burns fewer packets.
    ///
    /// `expanded` is the live frontier's node count. As long as it grows the
    /// search is healthy: a 200k-node parkour route legitimately needs many
    /// 50ms ticks, and cutting that short would turn a slow plan into a fake
    /// "no progress" verdict.
    fn wait_too_long(&mut self, at: Node, expanded: Option<usize>) -> bool {
        if let Some(now) = expanded
            && now > self.last_expanded
        {
            self.last_expanded = now;
            self.stalled_ticks = 0;
            return false;
        }
        self.stalled_ticks = self.stalled_ticks.saturating_add(1);
        let budget = self.config.max_unrootable_ticks.saturating_mul(20);
        if self.stalled_ticks > budget {
            self.error = Some(PilotError::NoProgress {
                at,
                ticks: self.stalled_ticks,
            });
            return true;
        }
        false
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
        if let Some(path) = self.preplanned.take() {
            let reached = path.goal().unwrap_or(goal);
            self.search = None;
            self.goal = Some(reached);
            self.resolved_goal = Some(reached);
            self.goal_candidates = None;
            self.planning_prefix = false;
            if path.edges.is_empty() {
                self.done = Some(reached);
                return PlanStatus::Ready;
            }
            self.executor = Some(Executor::start(
                self.config.exec.clone(),
                path,
                initial.position,
                initial.on_ground,
            ));
            self.stats.plans = self.stats.plans.saturating_add(1);
            return PlanStatus::Ready;
        }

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
                        None if navigator.node_unloaded(goal) => {
                            // The goal sits in terrain the client has not received
                            // yet. Not a verdict about the world: keep the goal
                            // as-is and let the search wait for the chunks.
                            goal
                        }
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
                Ok(search) => {
                    self.unrootable_ticks = 0;
                    self.search = Some(search);
                }
                Err(PathError::TimedOut { .. }) => return PlanStatus::Pending,
                Err(PathError::StartNotStanding(_)) => {
                    // `validate_initial_state` rejected the live pose: the
                    // player is embedded in a collider or touching a hazard.
                    // No search has happened, so this is not a reachability
                    // verdict. Emit a neutral movement sample (the settling
                    // channel) until the authoritative pose is rootable again.
                    self.unrootable_ticks = self.unrootable_ticks.saturating_add(1);
                    if self.unrootable_ticks > self.config.max_unrootable_ticks {
                        self.error = Some(PilotError::NoStandableStart {
                            at: node_at(initial.position),
                            ticks: self.unrootable_ticks,
                        });
                        return PlanStatus::Failed;
                    }
                    self.settling = true;
                    return PlanStatus::Pending;
                }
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
            navigator.advance_path_search(search, self.config.expansions_per_tick.max(1))
        };

        match progress {
            SearchProgress::Pending { .. } => {
                // Plan and walk at the same time. The frontier already holds a
                // physically verified prefix from the start to a node on the
                // search boundary; hand it to the executor now while the search
                // stays alive to extend the route from that breakpoint.
                if self.config.walk_while_planning
                    && self.executor.is_none()
                    && let Some(prefix) =
                        self.search.as_ref().and_then(PathSearch::best_partial_path)
                    && !prefix.edges.is_empty()
                {
                    // A greedy prefix is only worth walking if its end is
                    // closer to the goal than the pose we are standing on.
                    // Otherwise the pilot can orbit away from the destination
                    // forever: each reroot discards the frontier, so a complete
                    // route (and therefore a real `plans` count) never appears.
                    let from = node_at(initial.position);
                    let from_distance = node_distance_sq(from, goal);
                    let closer = prefix
                        .goal()
                        .is_some_and(|end| node_distance_sq(end, goal) < from_distance);
                    if closer {
                        self.prefix_regressions = 0;
                    } else {
                        self.prefix_regressions = self.prefix_regressions.saturating_add(1);
                    }
                    if closer || self.prefix_regressions <= MAX_PREFIX_REGRESSIONS {
                        self.planning_prefix = true;
                        self.executor = Some(Executor::start(
                            self.config.exec.clone(),
                            prefix,
                            initial.position,
                            initial.on_ground,
                        ));
                    }
                }
                let expanded = self.search.as_ref().map(|search| search.expanded());
                if self.executor.is_none()
                    && self.wait_too_long(node_at(initial.position), expanded)
                {
                    return PlanStatus::Failed;
                }
                // A Retrying step must advance physics: the host only sees a new
                // authoritative pose when a movement sample is submitted.
                if self.executor.is_none() {
                    self.settling = true;
                }
                PlanStatus::Pending
            }
            SearchProgress::Complete(path) => {
                self.search = None;
                self.planning_prefix = false;
                self.stalled_ticks = 0;
                self.last_expanded = 0;
                self.prefix_regressions = 0;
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
                self.planning_prefix = false;
                self.completed_route = None;
                // The frontier ran dry after the pilot had already walked part
                // of the route. That is a breakpoint, not a verdict: plan again
                // from the node the player actually stands on, a bounded number
                // of times, before declaring the goal unreachable.
                if self.stats.edges > 0 && self.stats.replans < self.config.max_replans {
                    if self.wait_too_long(node_at(initial.position), None) {
                        return PlanStatus::Failed;
                    }
                    self.stats.replans = self.stats.replans.saturating_add(1);
                    // A breakpoint is not a verdict, but waiting without a
                    // movement sample would deadlock a client-authoritative
                    // player. Advance physics until a fresh root is available.
                    self.settling = true;
                    return PlanStatus::Pending;
                }
                self.error = Some(PilotError::NoPath(error));
                PlanStatus::Failed
            }
        }
    }
}

/// Squared block distance, used only to compare a greedy prefix's end with
/// the pilot's current cell. No square root or floating point is needed.
fn node_distance_sq(a: Node, b: Node) -> u64 {
    let dx = (a.x - b.x) as i64;
    let dy = (a.y - b.y) as i64;
    let dz = (a.z - b.z) as i64;
    (dx * dx + dy * dy + dz * dz) as u64
}

fn node_at(position: [f64; 3]) -> Node {
    Node::new(
        position[0].floor() as i32,
        position[1].floor() as i32,
        position[2].floor() as i32,
    )
}
