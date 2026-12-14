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

use crate::astar::{MovementState, NavOptions, Navigator, Node, PathError};
use crate::blocks::BlockTable;
use crate::exec::{Executor, ExecutorConfig, MoveTick, Step};
use crate::physics::Physics;
use crate::world::BlockView;

use std::time::Duration;

/// Hard ceiling for the adaptive planning budget.
///
/// A planning tick that retries doubles its wall clock so a slow machine still
/// converges instead of livelocking on the same ceiling. The growth is capped
/// because this runs inside the 50 ms tick loop: a single plan that takes longer
/// than this stalls the client, which is worse than reporting a retry.
const PLAN_TIMEOUT_CEILING: Duration = Duration::from_millis(2_000);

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
    /// No plan this tick, but the pilot is still working on it.
    ///
    /// A planner that runs inside the tick loop has a wall-clock budget, so it
    /// can run out of time before it finishes. That is not a verdict about the
    /// world: the caller must send nothing this tick and try again, *not* tear
    /// the navigation down. Distinct from `Failed` precisely so a transient
    /// timeout cannot be reported as "unreachable".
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

/// Walks a player to a goal, replanning when the world disagrees.
pub struct Pilot {
    config: PilotConfig,
    goal: Option<Node>,
    executor: Option<Executor>,
    /// Set when the player is already standing on the goal, so there is no route to
    /// walk and no executor to drive.
    done: Option<Node>,
    error: Option<PilotError>,
    stats: PilotStats,
    /// The planning budget the caller asked for, restored after a successful
    /// plan so one hard moment does not make every later tick expensive.
    base_time_budget: Option<Duration>,
    /// Last caller-supplied player position, used to estimate observed velocity
    /// when the host does not expose a velocity sample directly.
    last_position: Option<[f64; 3]>,
}

impl Pilot {
    pub fn new(config: PilotConfig) -> Self {
        let base_time_budget = config.nav.time_budget;
        Self {
            config,
            base_time_budget,
            goal: None,
            executor: None,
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
        self.executor = None;
        self.done = None;
        self.error = None;
        self.stats = PilotStats::default();
        self.last_position = None;
    }

    pub fn goal(&self) -> Option<Node> {
        self.goal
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
        self.done = None;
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

        // A server position correction acknowledges the corrected position with
        // onGround=false. That flag alone is not proof that the player is falling:
        // the feet may already be exactly supported by a loaded floor. Resolve
        // this boundary case from the same collision geometry used by movement
        // physics, so the planner and executor agree about the first grounded tick.
        //
        // `supported` is deliberately *not* consulted when the caller says the
        // player is airborne and the feet are not resting on a surface: it answers
        // "is there a floor within a millimetre", which is the right question for
        // a correction and the wrong one for a fall in progress. Trusting it there
        // made a player hovering inside the goal cell count as grounded, so the
        // pilot planned from a standstill the player was not in.
        let grounded = on_ground || Physics::new(world, table).supported(position);
        let initial = MovementState::new(position, velocity, grounded);

        // Hovering inside the goal cell is not an arrival: the player is still
        // falling through it. Wait for the authoritative landing sample instead of
        // planning, because the goal snap below would move the target to a nearby
        // standing cell and the planner would happily route away from a waypoint
        // the player is about to land on.
        if !grounded && node_at(position) == goal {
            return PilotStep::Retrying;
        }

        if self.executor.is_none() && !self.plan(world, table, initial, goal) {
            return if self.error.is_some() {
                PilotStep::Failed
            } else {
                PilotStep::Retrying
            };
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
                    if !self.plan(world, table, initial, goal) {
                        return if self.error.is_some() {
                            PilotStep::Failed
                        } else {
                            PilotStep::Retrying
                        };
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
    fn plan<V: BlockView + ?Sized>(
        &mut self,
        world: &V,
        table: &BlockTable,
        initial: MovementState,
        goal: Node,
    ) -> bool {
        let position = initial.position;
        let mut navigator = Navigator::with_options(world, table, self.config.nav.clone());

        // Snap the goal before planning, but never canonicalize the start. The
        // planner must begin from the exact feet position and velocity observed
        // by the executor, including legitimate partial-footprint edge support.
        let goal = if self.config.goal_snap_radius > 0 {
            match navigator.snap_to_standing(goal, self.config.goal_snap_radius) {
                Some(snapped) => snapped,
                None => {
                    self.error = Some(PilotError::NoPath(PathError::GoalNotStanding(goal)));
                    return false;
                }
            }
        } else {
            goal
        };

        let planned = navigator.find_path_from_state(initial, goal);
        match planned {
            Ok(path) => {
                if path.edges.is_empty() {
                    self.done = Some(goal);
                    self.executor = None;
                    return true;
                }
                self.executor = Some(Executor::start(
                    self.config.exec.clone(),
                    path,
                    position,
                    initial.on_ground,
                ));
                self.stats.plans += 1;
                // Back to the caller's original budget: a single hard plan must
                // not leave every later tick paying the grown ceiling.
                self.config.nav.time_budget = self.base_time_budget;
                true
            }
            Err(PathError::TimedOut { .. }) => {
                // Running out of wall clock is not a verdict about the world. Keep
                // the goal and try again next tick; only a real
                // NoPath/GoalNotStanding is terminal. Reporting a timeout as
                // "unreachable" would be exactly the silent lie this project
                // forbids.
                //
                // Retrying with the *same* budget would be a livelock on a slow
                // machine: every attempt hits the ceiling at the same point and
                // the route never starts. The budget therefore grows on each
                // timeout, up to a ceiling that still keeps a single tick bounded.
                // The first attempt stays cheap, which is what keeps a normal
                // route responsive.
                // Growth is geometric *and* steep: doubling from 250 ms needs
                // four retries to reach two seconds, and each retry costs a whole
                // tick, so a real server that needs a slow plan spends seconds
                // reporting `planning` before it ever moves. A large first step
                // converges in one or two retries while the cheap first attempt
                // keeps the common case responsive.
                let current = self
                    .config
                    .nav
                    .time_budget
                    .unwrap_or(Duration::from_millis(250));
                let grown = (current * 4).min(PLAN_TIMEOUT_CEILING);
                self.config.nav.time_budget = Some(grown);
                false
            }
            Err(error) => {
                self.error = Some(PilotError::NoPath(error));
                false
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
