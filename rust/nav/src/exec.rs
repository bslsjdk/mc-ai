//! Replaying a planned [`Path`] one tick at a time.
//!
//! The planner in [`crate::astar`] decides *where* to walk. This module decides
//! what to send, tick by tick, and what to do when the world disagrees. It is
//! deliberately not a loop that "just follows the path": a bot that replays a
//! route blindly is the classic failure — one server correction, one drifting
//! float, or one block placed by another player, and it walks into a wall forever
//! while reporting that it is on route.
//!
//! Three things keep it honest:
//!
//! * **It replays the planner's own input sequence.** The per-tick input comes
//!   from [`MovePlan`], the same type the planner simulates with, so the executor
//!   cannot develop its own opinion about when to jump.
//! * **It notices when it stops making progress.** A route is a prediction. If the
//!   player has not advanced for [`ExecutorConfig::stuck_ticks`] ticks, the edge is
//!   abandoned and the caller is told to replan, rather than grinding into a wall
//!   until the node budget runs out somewhere else.
//! * **It never invents a position.** The executor's own simulation is advanced
//!   alongside, but the *reported* position comes from whoever owns the player.
//!   When the server corrects the player, [`Executor::resync`] takes that position
//!   and the current edge is dropped, because the edge was planned from somewhere
//!   the player no longer is.
//!
//! The world is passed to [`Executor::step`] rather than held in the struct. That
//! is not a style choice: a live session actor owns its `WorldState` mutably and
//! has to apply block updates *between* ticks, so anything that borrows the world
//! for longer than one call makes the whole crate impossible to integrate.

use crate::astar::{Edge, MovePlan, Node, Path};
use crate::blocks::BlockTable;
use crate::physics::{Physics, Tick, TickInput};
use crate::world::BlockView;

/// How the executor is configured. Defaults are what a 20 tps server expects.
#[derive(Debug, Clone)]
pub struct ExecutorConfig {
    /// Ticks without net progress before the edge is abandoned.
    ///
    /// A walk edge is a handful of ticks and a water edge can be over a hundred,
    /// so this is a *stall* timer, not an edge-length limit: it only counts ticks
    /// in which the player did not get closer to the edge's target.
    pub stuck_ticks: u32,
    /// Hard cap on how long one edge may run, as a backstop.
    ///
    /// Independent of the stall timer, because an edge that circles without ever
    /// getting closer would otherwise never trip it.
    pub max_edge_ticks: u32,
    /// Distance at which an edge counts as arrived, in blocks.
    ///
    /// Not zero: the player is a 0.6 box moving in small steps and the target is a
    /// cell centre, so requiring exact equality means never arriving.
    pub arrival_radius: f64,
    /// Whether to hold jump in liquid. Off means a channel is fatal, so it defaults
    /// to on; it exists so a test can prove the water path matters.
    pub swim: bool,
}

impl Default for ExecutorConfig {
    fn default() -> Self {
        Self {
            stuck_ticks: 20,
            max_edge_ticks: 160,
            arrival_radius: 0.35,
            swim: true,
        }
    }
}

/// One tick the caller must send.
///
/// `on_ground` is part of it because the movement packet carries it and the
/// server checks it: a client that claims to be grounded while falling is
/// corrected, and a correction mid-route costs a replan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveTick {
    pub input: TickInput,
    /// The exact position produced by the executor's physics step.
    ///
    /// The client adapter must send this state rather than running a second
    /// physics simulation: edge hand-offs (for example, jumps planned from
    /// horizontal rest) may intentionally normalize the incoming velocity.
    pub position: [f64; 3],
    /// Velocity paired with the position, from the same single simulation step.
    pub velocity: [f64; 3],
    pub on_ground: bool,
}

/// What the executor wants done next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Send this movement for this tick.
    Move(MoveTick),
    /// The current edge is finished; advance to the next one.
    EdgeDone { to: Node },
    /// The route is finished.
    Arrived { at: Node },
    /// The current edge is not working. Replan from `at`.
    Stuck { at: Node, edge: usize, ticks: u32 },
}

/// One edge being replayed.
#[derive(Debug, Clone)]
struct Active {
    edge: Edge,
    plan: MovePlan,
    /// Verbatim inputs for an edge found by the exact jump search.
    ///
    /// When present the plan is ignored: the move was discovered by searching,
    /// not named by a strategy, so there is nothing to reconstruct from flags.
    exact: Option<Vec<crate::jump::InputTick>>,
    /// Ticks spent on this edge so far.
    ticks: u32,
    /// Whether the jump has already been pressed on this edge.
    jumped: bool,
    /// Best (smallest) distance to the target seen so far, for stall detection.
    best_distance: f64,
    /// Ticks since `best_distance` last improved.
    idle: u32,
    /// True while this edge must be simulated from a horizontal standstill.
    ///
    /// A planned jump was verified from rest. The authoritative sync feeds the
    /// server's real velocity back in on every tick, so zeroing it once when the
    /// edge starts is undone immediately; the suppression has to happen where the
    /// simulation reads the velocity.
    from_rest: bool,
}

/// Replays a path against a world supplied per tick.
///
/// The executor owns the *simulated* position and velocity, and is told the real
/// one whenever it changes hands ([`Self::start`], [`Self::resync`]). That split is
/// what makes the module testable without a server: the same code runs against a
/// [`crate::world::GridWorld`] in tests and against a live client in production.
pub struct Executor {
    config: ExecutorConfig,
    path: Path,
    position: [f64; 3],
    velocity: [f64; 3],
    on_ground: bool,
    active: Option<Active>,
    edge_index: usize,
    finished: bool,
    /// Once a caller supplies player state, arrival and stall checks use that
    /// observed state rather than letting the internal prediction claim success.
    authoritative_state: bool,
}

impl Executor {
    /// Start following `path` from `position`.
    ///
    /// `position` is the caller's authoritative position, not the path's start
    /// node: a player is never exactly on a cell centre, and pretending otherwise
    /// makes the first edge fail its arrival test.
    pub fn start(config: ExecutorConfig, path: Path, position: [f64; 3], on_ground: bool) -> Self {
        let mut executor = Self {
            config,
            path,
            position,
            velocity: [0.0, 0.0, 0.0],
            on_ground,
            active: None,
            edge_index: 0,
            finished: false,
            authoritative_state: false,
        };
        executor.begin_edge();
        executor
    }

    /// Remaining edges, for diagnostics.
    pub fn remaining_edges(&self) -> usize {
        self.path.edges.len().saturating_sub(self.edge_index)
    }

    /// Current simulated position.
    pub const fn position(&self) -> [f64; 3] {
        self.position
    }

    /// Whether the simulation has the player on the ground.
    ///
    /// Exposed because the caller needs it: the movement packet reports `on_ground`
    /// to the server, and a bot that claims to be grounded while falling gets
    /// corrected. Also the honest answer to "did that jump land".
    pub const fn on_ground(&self) -> bool {
        self.on_ground
    }

    /// Current simulated per-tick velocity.
    ///
    /// Exposed for dry-run route previews that must carry the exact kinematic
    /// state from one executor segment into the next.
    pub const fn velocity(&self) -> [f64; 3] {
        self.velocity
    }

    /// True once the last edge has been completed.
    pub const fn is_finished(&self) -> bool {
        self.finished
    }

    /// Index of the edge being replayed.
    pub const fn edge_index(&self) -> usize {
        self.edge_index
    }

    /// Accept an authoritative position, e.g. after a server correction.
    ///
    /// The active edge is dropped rather than adjusted: it was planned from a
    /// position the player is no longer at, and the remaining ticks of it are a
    /// guess. Returning the node the caller should replan from keeps the decision
    /// visible instead of hiding it here.
    pub fn resync(&mut self, position: [f64; 3], on_ground: bool) -> Node {
        self.position = position;
        self.velocity = [0.0, 0.0, 0.0];
        self.on_ground = on_ground;
        self.authoritative_state = false;
        self.active = None;
        self.begin_edge();
        node_at(position)
    }

    /// Replace the prediction with the latest player sample without discarding
    /// the active edge. Velocity is the observed per-tick displacement supplied
    /// by the owning client/session. This makes progress and arrival depend on
    /// movement that actually happened, not movement the simulation merely
    /// predicted and the server may have rejected.
    pub fn sync_authoritative_state(
        &mut self,
        position: [f64; 3],
        velocity: [f64; 3],
        on_ground: bool,
    ) {
        self.position = position;
        let mut velocity = velocity;
        // Named jump edges are planned from horizontal rest. Reapply that same
        // hand-off rule when the first authoritative sample arrives; otherwise
        // the sync would immediately undo begin_edge's reset and invalidate the
        // verified jump trajectory. Exact-input jumps retain their searched
        // initial velocity and must not be reset here.
        if self.active.as_ref().is_some_and(|active| {
            active.edge.jump && (!active.edge.exact || self.edge_index != 0) && active.ticks == 0
        }) {
            velocity[0] = 0.0;
            velocity[2] = 0.0;
        }
        self.velocity = velocity;
        self.on_ground = on_ground;
        self.authoritative_state = true;

        if let Some(active) = self.active.as_mut() {
            let distance = distance_xz(position, edge_target(active.edge));
            if distance < active.best_distance - 1.0e-4 {
                active.best_distance = distance;
                active.idle = 0;
            } else {
                active.idle = active.idle.saturating_add(1);
            }
        }
    }

    fn begin_edge(&mut self) {
        let Some(edge) = self.path.edges.get(self.edge_index).copied() else {
            self.active = None;
            self.finished = true;
            return;
        };
        // A planned jump was verified from rest, so it must start from rest.
        // Carrying the previous edge's momentum into it made a chain of jumps
        // land off-target and report itself stuck, which looked like a planning
        // bug but was an initial-condition mismatch.
        // A planned jump is replayed from the standstill the planner verified it
        // from. Enforced at simulation time (see `Active::from_rest`) rather than
        // here, because the authoritative sync rewrites `self.velocity` on every
        // tick and would immediately undo a reset performed once.
        let from_rest = edge.jump && (!edge.exact || self.edge_index != 0);
        let target = edge_target(edge);
        let exact = self.path.exact_inputs.get(&self.edge_index).cloned();
        self.active = Some(Active {
            edge,
            plan: edge.plan(),
            exact,
            ticks: 0,
            jumped: false,
            best_distance: distance_xz(self.position, target),
            idle: 0,
            from_rest,
        });
    }

    /// Produce the input for the next tick and advance the simulation.
    ///
    /// The returned [`Step`] is what the caller sends: a [`Step::Move`] becomes one
    /// `update_movement` call, and the other variants mean "stop and think". The
    /// executor keeps simulating in all cases, because the next tick's input
    /// depends on where the player is.
    pub fn step<V: BlockView + ?Sized>(&mut self, world: &V, table: &BlockTable) -> Step {
        if self.finished {
            return Step::Arrived {
                at: node_at(self.position),
            };
        }
        // Borrow, not move: `Active` now carries the exact input sequence for a
        // searched jump, so it is no longer `Copy`. Moving it out would make the
        // whole struct unavailable for the rest of the function.
        let Some(active) = self.active.as_ref() else {
            self.finished = true;
            return Step::Arrived {
                at: node_at(self.position),
            };
        };

        // Copy out everything the borrow is needed for, then drop it: the rest of
        // the function mutates `self`, and holding an `&Active` across that does
        // not compile.
        let active_edge = active.edge;
        let active_ticks_now = active.ticks;
        let active_idle = active.idle;
        let active_jumped = active.jumped;
        let active_plan = active.plan;
        let active_exact = active.exact.clone();
        let from_rest = active.from_rest;

        let mut physics = Physics::new(world, table);
        let in_liquid_before_tick = physics.in_liquid(self.position);
        let target = edge_target(active_edge);
        let tolerance = if active_edge.airborne {
            self.config.arrival_radius * 2.0
        } else {
            self.config.arrival_radius
        };
        // The planner calls an edge arrived when the player lands in the target
        // *block*, not within a radius of its centre. Both rules must agree or
        // the executor keeps driving past a landing the planner already counted.
        let in_target_block = node_at(self.position) == active_edge.to;
        let landed = node_at(self.position);
        let from_node = self.path.nodes.get(self.edge_index).copied();
        // The planner reads an edge's endpoint off the physics; it does not
        // require the player to stop on a pre-named cell centre. If the live
        // player has come to rest on a *different, standable* cell, that move
        // is finished and the pilot continues from the real node. Requiring
        // `landed == edge.to` made a hop that overshot its predicted cell fly
        // past every remaining edge until it fell off the course.
        // Only once the edge's own verified input sequence has been replayed:
        // every walked cell is a standable "landing", so accepting one earlier
        // would end a 13-tick jump after a single step.
        let landed_new_cell = active_ticks_now >= active_edge.duration
            && from_node.is_none_or(|node| node != landed)
            && physics.standable(landed.x, landed.y, landed.z);

        // When the session supplies authoritative samples, only an already
        // observed arrival can advance the path. The simulated next position is
        // useful for producing this tick's input, but it is not proof that the
        // server accepted the movement.
        if self.authoritative_state {
            let distance = distance_xz(self.position, target);
            let can_arrive = if in_liquid_before_tick {
                self.config.swim
            } else {
                self.on_ground
            };
            if (distance <= tolerance || in_target_block || landed_new_cell) && can_arrive {
                let to = landed;
                self.edge_index += 1;
                self.begin_edge();
                return if self.finished {
                    Step::Arrived { at: to }
                } else {
                    Step::EdgeDone { to }
                };
            }
        }

        // Check an observed arrival before declaring the edge stalled. A player
        // can legitimately reach the target on the same sample that exhausts the
        // no-progress counter.
        // Budget from the edge's own measured duration rather than a fixed cap:
        // an edge found by the exact search can be longer than any named
        // strategy, and `max_edge_ticks` is a planner limit (how long one
        // simulated move may run), not a statement about replay time.
        //
        // The allowance is generous on purpose. The planner ends an edge when the
        // player lands in a *different cell*; the executor ends it when the
        // player is within `arrival_radius` of that cell's centre. Those two
        // stopping rules differ by up to a block, so a faithful replay routinely
        // needs several extra ticks - a tight `duration + 8` made a walkable
        // route report itself stuck. `stuck_ticks` still guards real stalls.
        let tick_budget = active_edge.duration.max(24).saturating_add(16);
        if active_ticks_now >= tick_budget || active_idle >= self.config.stuck_ticks {
            let edge = self.edge_index;
            let ticks = active_ticks_now;
            self.active = None;
            return Step::Stuck {
                at: node_at(self.position),
                edge,
                ticks,
            };
        }

        let mut jumped = active_jumped;
        let active_ticks = active_ticks_now;
        let input = if !self.config.swim && in_liquid_before_tick {
            // Water is refused by configuration: hold nothing, so the caller sees
            // the player sink and can report a route that needs swimming.
            TickInput {
                yaw: active_plan.yaw,
                ..TickInput::default()
            }
        } else {
            match active_exact
                .as_ref()
                .and_then(|inputs| inputs.get(active_ticks as usize))
            {
                // An exact edge is replayed verbatim: it was found by searching
                // the input space, so no strategy can reconstruct it.
                Some(input) => TickInput {
                    forward: input.forward,
                    strafe: input.strafe,
                    yaw: input.yaw,
                    jump: input.jump,
                    sneak: false,
                    sprint: input.sprint,
                    flying: false,
                },
                // `!self.on_ground` is the same latch the planner uses: the air
                // yaw takes effect on the tick after take-off, so a curving jump
                // replays as it was planned instead of straightening out.
                None => active_plan.input_with_air(
                    active_ticks,
                    &mut jumped,
                    in_liquid_before_tick,
                    !self.on_ground,
                ),
            }
        };

        let sim_velocity = if from_rest && active_ticks_now == 0 {
            // Rest is the jump's initial condition, not a per-tick velocity clamp.
            // Once the first tick has run, preserve the momentum accumulated by
            // the jump trajectory even when authoritative samples arrive each tick.
            [0.0, self.velocity[1], 0.0]
        } else {
            self.velocity
        };
        let tick = physics.tick(self.position, sim_velocity, input);
        self.apply(tick);

        if let Some(active) = self.active.as_mut() {
            active.ticks += 1;
            active.jumped = jumped;
        }

        // Standalone executor users have no external movement authority, so its
        // own physics model remains the arrival oracle. Pilot/session users set
        // authoritative_state and wait for the next observed sample instead.
        if !self.authoritative_state {
            let in_liquid_after_tick = physics.in_liquid(self.position);
            let distance = distance_xz(self.position, target);
            let can_arrive = if in_liquid_after_tick {
                self.config.swim
            } else {
                self.on_ground
            };
            let in_target_block = node_at(self.position) == active_edge.to;
            let landed_after_tick = node_at(self.position);
            let landed_new_cell = active_ticks_now >= active_edge.duration
                && from_node.is_none_or(|node| node != landed_after_tick)
                && physics.standable(
                    landed_after_tick.x,
                    landed_after_tick.y,
                    landed_after_tick.z,
                );
            if (distance <= tolerance || in_target_block || landed_new_cell) && can_arrive {
                let to = landed_after_tick;
                self.edge_index += 1;
                self.begin_edge();
                return if self.finished {
                    Step::Arrived { at: to }
                } else {
                    Step::EdgeDone { to }
                };
            }

            if let Some(active) = self.active.as_mut() {
                if distance < active.best_distance - 1.0e-4 {
                    active.best_distance = distance;
                    active.idle = 0;
                } else {
                    active.idle += 1;
                }
            }
        }

        Step::Move(MoveTick {
            input,
            position: self.position,
            velocity: self.velocity,
            on_ground: self.on_ground,
        })
    }

    fn apply(&mut self, tick: Tick) {
        self.position = tick.position;
        self.velocity = tick.velocity;
        self.on_ground = tick.on_ground;
    }
}

/// Where an edge is trying to get to, on the horizontal plane.
fn edge_target(edge: Edge) -> (f64, f64) {
    // The planner expanded the next node from this edge's simulated endpoint,
    // so the executor must aim at that same point. Judging arrival against the
    // cell centre instead is what made a jump chain accumulate drift.
    (edge.end_state.position[0], edge.end_state.position[2])
}

fn distance_xz(position: [f64; 3], target: (f64, f64)) -> f64 {
    let dx = position[0] - target.0;
    let dz = position[2] - target.1;
    (dx * dx + dz * dz).sqrt()
}

/// The block the player's feet are in, matching [`crate::astar`]'s node rule.
fn node_at(position: [f64; 3]) -> Node {
    Node::new(
        position[0].floor() as i32,
        position[1].floor() as i32,
        position[2].floor() as i32,
    )
}
