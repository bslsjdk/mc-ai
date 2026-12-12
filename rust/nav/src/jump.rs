//! Exact-input jump search: the "player can do it, so the bot must do it" layer.
//!
//! The rest of the crate plans with a handful of named strategies — walk, jump,
//! sprint-jump, plus a few mid-air turns. That is a *belief about movement*
//! written by the author, and it has a hard ceiling: any jump whose solution is
//! not one of those named inputs is reported as impossible, even when a player
//! clears it easily.
//!
//! This module removes the named-strategy list. It samples a bounded input
//! lattice — forward/strafe choices, yaw increments, jump and sprint — and runs
//! each candidate through the same [`crate::physics`] model as the executor.
//! A success is concrete: a per-tick input sequence that lands on the target.
//! The lattice is not the entire continuous input space, so a budget miss or an
//! unsampled control sequence is never presented as proof of impossibility.
//!
//! ## Why it is a separate search and not A*
//!
//! A* needs a discrete graph. The underlying input/state space is continuous
//! (position, velocity and yaw), so this uses a beam search over physics states
//! and samples a finite set of controls at each tick. This is an approximation
//! with explicit resolution and work limits, not an exhaustive proof over floats.
//!
//! ## What makes it terminate
//!
//! Three budgets, all explicit: ticks per attempt, beams per tick, attempts per
//! jump. When any runs out the answer is [`JumpFailure::Budget`], which is
//! reported as "not proven impossible", never as "impossible". A search that
//! says "impossible" when it merely ran out of time is the exact failure this
//! module exists to prevent.

use std::collections::HashMap;

use crate::blocks::BlockTable;
use crate::physics::{Physics, TickInput};
use crate::world::BlockView;

/// One tick of a concrete input sequence.
///
/// Deliberately the same shape as [`TickInput`], but with `yaw` resolved: a
/// sequence is *the* keys, not a plan to be interpreted later.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputTick {
    pub forward: f64,
    pub strafe: f64,
    pub yaw: f64,
    pub jump: bool,
    pub sprint: bool,
}

impl InputTick {
    fn to_input(self) -> TickInput {
        TickInput {
            forward: self.forward,
            strafe: self.strafe,
            yaw: self.yaw,
            jump: self.jump,
            sneak: false,
            sprint: self.sprint,
            flying: false,
        }
    }
}

/// A found jump: the inputs, tick by tick, from take-off to landing.
#[derive(Debug, Clone, PartialEq)]
pub struct JumpSolution {
    pub ticks: Vec<InputTick>,
    /// Where the player ends up, in world coordinates.
    pub landing: [f64; 3],
    /// Highest y reached, for a caller that wants to know the arc height.
    pub peak_y: f64,
}

/// Why a jump search produced no solution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpFailure {
    /// No input ever left the ground: the target is not a jump at all.
    NeverLeftGround,
    /// Every budget was exhausted. **Not** a proof of impossibility.
    Budget,
    /// The start position is already inside geometry.
    StartBlocked,
}

/// Search budgets. Every one of them is a real limit on work, and hitting any
/// of them returns [`JumpFailure::Budget`] rather than a false "impossible".
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JumpSearchConfig {
    /// Longest single attempt, in ticks. A vanilla jump arc is under 20 ticks;
    /// 60 leaves room for a drop onto a lower platform.
    pub max_ticks: u32,
    /// States kept per tick. Higher finds tighter jumps and costs linearly.
    pub beam: usize,
    /// Distinct take-off yaws tried.
    pub yaw_samples: usize,
    /// Yaw resolution around the aim direction, in degrees. The fine pass only
    /// runs near yaws that already looked promising.
    pub yaw_span: f64,
    /// Attempts allowed before giving up. One attempt = one full beam search
    /// from a given take-off state.
    pub attempts: usize,
}

impl Default for JumpSearchConfig {
    fn default() -> Self {
        Self {
            max_ticks: 60,
            beam: 48,
            yaw_samples: 32,
            yaw_span: 12.0,
            attempts: 3,
        }
    }
}

/// One node of the beam: a real physics state plus the inputs that produced it.
#[derive(Debug, Clone)]
struct State {
    position: [f64; 3],
    velocity: [f64; 3],
    on_ground: bool,
    ticks: Vec<InputTick>,
    peak_y: f64,
    /// Target-distance score, with vertical error weighted twice.
    distance: f64,
}

/// Search for any input sequence that takes the player from `start` to a
/// standing position on `target`.
///
/// `start` and `target` are feet positions in world coordinates. The target is
/// satisfied by being on the ground within one block of the target column, which
/// is the same tolerance the executor uses to call an edge arrived.
///
/// The returned sequence is *verified*: it was produced by running the physics,
/// so replaying it through the same physics reproduces the landing. It is not a
/// sketch that a later stage has to make work.
pub fn search_jump<V: BlockView + ?Sized>(
    world: &V,
    table: &BlockTable,
    start: [f64; 3],
    start_velocity: [f64; 3],
    start_on_ground: bool,
    target: [f64; 3],
    config: JumpSearchConfig,
) -> Result<JumpSolution, JumpFailure> {
    let mut physics = Physics::new(world, table);
    if !physics.free(start) {
        return Err(JumpFailure::StartBlocked);
    }

    // The aim direction is the straight line to the target. Everything else is
    // sampled around it: a player does not pick a random heading, they look at
    // where they want to go and adjust.
    let dx = target[0] - start[0];
    let dz = target[2] - start[2];
    let aim = (-dx).atan2(dz).to_degrees();

    let mut best_yaw = aim;
    let mut ever_left_ground = false;
    for attempt in 0..config.attempts {
        // Attempt 0 uses the full sampled fan; later attempts narrow around the
        // best yaw found so far, which is how a coarse pass becomes pixel-tight.
        let span = if attempt == 0 { 180.0 } else { config.yaw_span };
        let samples = if attempt == 0 {
            config.yaw_samples
        } else {
            config.yaw_samples * 2
        };

        let mut beam: Vec<State> = Vec::with_capacity(config.beam * 2);
        for index in 0..samples {
            let offset = if samples == 1 {
                0.0
            } else {
                -span / 2.0 + span * (index as f64) / ((samples - 1) as f64)
            };
            let yaw = best_yaw + offset;
            // On the ground the player accelerates from rest, so the first tick
            // is a real choice: jump immediately, or build speed first. Both are
            // sampled, because "jump now" and "run two ticks then jump" land in
            // different places and only one of them may clear the gap.
            for run_up in 0..=RUN_UP_SAMPLES {
                if let Some(state) = run_up_state(
                    &mut physics,
                    start,
                    start_velocity,
                    start_on_ground,
                    target,
                    yaw,
                    run_up,
                ) {
                    beam.push(state);
                }
            }
        }
        if beam.is_empty() {
            continue;
        }

        let mut left_ground = false;
        for _tick in 0..config.max_ticks {
            let mut next: Vec<State> = Vec::with_capacity(beam.len() * BRANCHES);
            for state in &beam {
                if state.on_ground && !state.ticks.is_empty() {
                    // Landed. Only a landing on the target counts; anything else
                    // is a dead end for this attempt.
                    if landed_on(state, target) {
                        return Ok(JumpSolution {
                            ticks: state.ticks.clone(),
                            landing: state.position,
                            peak_y: state.peak_y,
                        });
                    }
                    continue;
                }
                for input in branch_inputs(state) {
                    let tick = physics.tick(state.position, state.velocity, input.to_input());
                    if !tick.position.iter().all(|value| value.is_finite())
                        || !tick.velocity.iter().all(|value| value.is_finite())
                    {
                        continue;
                    }
                    let mut ticks = state.ticks.clone();
                    ticks.push(input);
                    let mut peak_y = state.peak_y;
                    if tick.position[1] > peak_y {
                        peak_y = tick.position[1];
                    }
                    let ddx = tick.position[0] - target[0];
                    let ddz = tick.position[2] - target[2];
                    let ddy = tick.position[1] - target[1];
                    let distance = ddx * ddx + ddz * ddz + 2.0 * ddy * ddy;
                    if !tick.on_ground {
                        left_ground = true;
                    }
                    next.push(State {
                        position: tick.position,
                        velocity: tick.velocity,
                        on_ground: tick.on_ground,
                        ticks,
                        peak_y,
                        distance,
                    });
                }
            }
            if next.is_empty() {
                break;
            }
            // Keep the states closest to the target. Sorting by distance alone
            // would keep only states that are already near, so a tenth of the
            // beam is reserved for states that are still rising: a jump has to
            // go up before it comes down on the far side.
            next.sort_by(|a, b| {
                a.distance
                    .partial_cmp(&b.distance)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let keep = config.beam;
            if next.len() > keep {
                let rising = next.iter().filter(|state| state.velocity[1] > 0.0).count();
                let reserved = (keep / 10).min(rising);
                let mut kept: Vec<State> = Vec::with_capacity(keep);
                let mut taken_rising = 0usize;
                for state in next.iter() {
                    if taken_rising < reserved && state.velocity[1] > 0.0 {
                        kept.push(state.clone());
                        taken_rising += 1;
                    }
                }
                for state in next.iter() {
                    if kept.len() >= keep {
                        break;
                    }
                    if taken_rising > 0 && state.velocity[1] > 0.0 {
                        // Already represented by the reserved slots.
                        continue;
                    }
                    kept.push(state.clone());
                }
                next = kept;
            }
            beam = next;
        }
        ever_left_ground |= left_ground;
        if let Some(best) = beam
            .iter()
            .min_by(|left, right| left.distance.total_cmp(&right.distance))
            && let Some(first_input) = best.ticks.first()
        {
            best_yaw = first_input.yaw;
        }
    }
    Err(if ever_left_ground {
        JumpFailure::Budget
    } else {
        JumpFailure::NeverLeftGround
    })
}

/// Run-up lengths sampled before take-off, in ticks.
///
/// Zero is a standstill jump; four is enough to reach sprint speed from rest, so
/// the range covers "no run-up" through "fully sprinting".
const RUN_UP_SAMPLES: u32 = 4;

/// Inputs tried per state per tick.
///
/// The branching is over *steering*, not over keys: a player in the air chooses
/// a direction to hold, and holding forward is what acceleration uses. Strafe is
/// sampled because a diagonal hold reaches places a pure forward hold cannot.
const BRANCHES: usize = 5;

fn run_up_state<V: BlockView + ?Sized>(
    physics: &mut Physics<'_, V>,
    start: [f64; 3],
    start_velocity: [f64; 3],
    start_on_ground: bool,
    target: [f64; 3],
    yaw: f64,
    run_up: u32,
) -> Option<State> {
    let mut position = start;
    let mut velocity = start_velocity;
    if run_up > 0 && !start_on_ground {
        return None;
    }
    let mut ticks = Vec::with_capacity(run_up as usize + 1);
    let mut peak_y = start[1];
    for _ in 0..run_up {
        let input = InputTick {
            forward: 1.0,
            strafe: 0.0,
            yaw,
            jump: false,
            sprint: true,
        };
        let tick = physics.tick(position, velocity, input.to_input());
        if !tick.position.iter().all(|value| value.is_finite()) {
            return None;
        }
        position = tick.position;
        velocity = tick.velocity;
        ticks.push(input);
        if position[1] > peak_y {
            peak_y = position[1];
        }
        if !tick.on_ground {
            // Running off a ledge is not a run-up; this attempt is already in
            // the air and the jump press would do nothing.
            return None;
        }
    }
    // The jump press itself: holding forward and pressing jump on this tick.
    let press = InputTick {
        forward: 1.0,
        strafe: 0.0,
        yaw,
        jump: true,
        sprint: true,
    };
    let tick = physics.tick(position, velocity, press.to_input());
    if !tick.position.iter().all(|value| value.is_finite()) {
        return None;
    }
    ticks.push(press);
    let ddx = tick.position[0] - target[0];
    let ddz = tick.position[2] - target[2];
    let ddy = tick.position[1] - target[1];
    Some(State {
        position: tick.position,
        velocity: tick.velocity,
        on_ground: tick.on_ground,
        ticks,
        peak_y: peak_y.max(tick.position[1]),
        distance: ddx * ddx + ddz * ddz + 2.0 * ddy * ddy,
    })
}

/// Steering choices available on one tick.
///
/// In the air the useful knob is the facing, so the same "hold forward" is tried
/// at a small fan of yaws; on the ground strafe matters because it lets the
/// player start the run-up at an angle. Jump is not re-pressed in the air: a
/// vanilla jump is a single press and pressing again does nothing.
fn branch_inputs(state: &State) -> [InputTick; BRANCHES] {
    let last_yaw = state.ticks.last().map_or(0.0, |tick| tick.yaw);
    if state.on_ground {
        [
            InputTick {
                forward: 1.0,
                strafe: 0.0,
                yaw: last_yaw,
                jump: false,
                sprint: true,
            },
            InputTick {
                forward: 1.0,
                strafe: 1.0,
                yaw: last_yaw,
                jump: false,
                sprint: true,
            },
            InputTick {
                forward: 1.0,
                strafe: -1.0,
                yaw: last_yaw,
                jump: false,
                sprint: true,
            },
            InputTick {
                forward: 0.0,
                strafe: 0.0,
                yaw: last_yaw,
                jump: false,
                sprint: false,
            },
            InputTick {
                forward: 1.0,
                strafe: 0.0,
                yaw: last_yaw,
                jump: true,
                sprint: true,
            },
        ]
    } else {
        // Airborne: small yaw fan around the current heading. Vanilla air
        // acceleration is 0.02, so a large instant turn mostly wastes the tick;
        // 11.25 degrees per tick is what a player's mouse does anyway.
        [
            InputTick {
                forward: 1.0,
                strafe: 0.0,
                yaw: last_yaw - 11.25,
                jump: false,
                sprint: true,
            },
            InputTick {
                forward: 1.0,
                strafe: 0.0,
                yaw: last_yaw,
                jump: false,
                sprint: true,
            },
            InputTick {
                forward: 1.0,
                strafe: 0.0,
                yaw: last_yaw + 11.25,
                jump: false,
                sprint: true,
            },
            InputTick {
                forward: 1.0,
                strafe: 1.0,
                yaw: last_yaw,
                jump: false,
                sprint: true,
            },
            InputTick {
                forward: 1.0,
                strafe: -1.0,
                yaw: last_yaw,
                jump: false,
                sprint: true,
            },
        ]
    }
}

/// True when the state has landed on the target column.
///
/// One block of horizontal tolerance, matching the executor's arrival radius: the
/// player is a 0.6 box and the target is a cell, so demanding the exact centre
/// would reject every real landing.
fn landed_on(state: &State, target: [f64; 3]) -> bool {
    let dx = state.position[0] - target[0];
    let dz = state.position[2] - target[2];
    let dy = state.position[1] - target[1];
    (dx * dx + dz * dz).sqrt() <= 1.0 && dy.abs() <= 1.0
}

/// Cache key for a jump query, so a planner does not search the same jump twice.
///
/// Quantised to a tenth of a block: two starts 0.02 apart have the same answer
/// for planning purposes, and exact keys would defeat the cache entirely because
/// the player never lands on the same float twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct JumpKey {
    sx: i64,
    sy: i64,
    sz: i64,
    tx: i64,
    ty: i64,
    tz: i64,
}

impl JumpKey {
    pub fn new(start: [f64; 3], target: [f64; 3]) -> Self {
        Self {
            sx: quantise(start[0]),
            sy: quantise(start[1]),
            sz: quantise(start[2]),
            tx: quantise(target[0]),
            ty: quantise(target[1]),
            tz: quantise(target[2]),
        }
    }
}

fn quantise(value: f64) -> i64 {
    (value * 10.0).round() as i64
}

/// Memoised jump search.
///
/// A path search asks the same "can I get from this cell to that cell" question
/// many times as it explores. Keep one cache per immutable world; configuration
/// is part of the key so a small search cannot poison a larger retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SearchKey {
    jump: JumpKey,
    max_ticks: u32,
    beam: usize,
    yaw_samples: usize,
    yaw_span_milli_degrees: i64,
    attempts: usize,
}

impl SearchKey {
    fn new(start: [f64; 3], target: [f64; 3], config: JumpSearchConfig) -> Self {
        Self {
            jump: JumpKey::new(start, target),
            max_ticks: config.max_ticks,
            beam: config.beam,
            yaw_samples: config.yaw_samples,
            yaw_span_milli_degrees: (config.yaw_span * 1000.0).round() as i64,
            attempts: config.attempts,
        }
    }
}

#[derive(Default)]
pub struct JumpCache {
    solutions: HashMap<SearchKey, Option<JumpSolution>>,
}

impl JumpCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.solutions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.solutions.is_empty()
    }

    /// Look up, or search and remember.
    ///
    /// Results are cached per search configuration. Because the budget and beam
    /// are part of the key, a `Budget` result can be reused for identical work
    /// without poisoning a later call with a larger search. Reuse this cache only
    /// with the same immutable world.
    pub fn get_or_search<V: BlockView + ?Sized>(
        &mut self,
        world: &V,
        table: &BlockTable,
        start: [f64; 3],
        target: [f64; 3],
        config: JumpSearchConfig,
    ) -> Option<&JumpSolution> {
        let key = SearchKey::new(start, target, config);
        if !self.solutions.contains_key(&key) {
            match search_jump(world, table, start, [0.0; 3], true, target, config) {
                Ok(solution) => {
                    self.solutions.insert(key, Some(solution));
                }
                Err(
                    JumpFailure::Budget | JumpFailure::NeverLeftGround | JumpFailure::StartBlocked,
                ) => {
                    // The config is part of SearchKey, so a larger budget has a
                    // different entry and can still retry this same jump.
                    self.solutions.insert(key, None);
                }
            }
        }
        self.solutions.get(&key).and_then(Option::as_ref)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::GridWorld;

    const STONE: i32 = 1;

    fn table() -> BlockTable {
        BlockTable::builtin().expect("embedded block table compiles")
    }

    fn world() -> GridWorld {
        let mut world = GridWorld::new(-64, 384);
        world.flat(0, STONE);
        world
    }

    fn feet(x: i32, y: i32, z: i32) -> [f64; 3] {
        [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5]
    }

    /// Replay a found solution through the same physics and check it lands.
    fn replay(world: &GridWorld, table: &BlockTable, start: [f64; 3], solution: &JumpSolution) {
        let mut physics = Physics::new(world, table);
        let mut position = start;
        let mut velocity = [0.0, 0.0, 0.0];
        for input in &solution.ticks {
            let tick = physics.tick(position, velocity, input.to_input());
            position = tick.position;
            velocity = tick.velocity;
        }
        for (found, replayed) in solution.landing.iter().zip(position.iter()) {
            assert!(
                (found - replayed).abs() < 1.0e-9,
                "the solution does not replay: {found} vs {replayed}"
            );
        }
    }

    #[test]
    fn finds_a_straight_one_block_gap() {
        let table = table();
        let mut world = world();
        for z in -64..=64 {
            world.set(2, -1, z, 0);
        }
        let start = feet(0, 0, 0);
        let target = feet(4, 0, 0);
        let solution = search_jump(
            &world,
            &table,
            start,
            [0.0; 3],
            true,
            target,
            JumpSearchConfig::default(),
        )
        .expect("a one-block gap is jumpable");
        replay(&world, &table, start, &solution);
        println!(
            "one-block gap: {} input ticks, landed at {:?}",
            solution.ticks.len(),
            solution.landing
        );
    }

    #[test]
    fn finds_a_jump_that_needs_a_run_up() {
        // Two air columns. A standstill jump cannot cross this; only a jump that
        // has built speed can. The search must find the run-up by itself.
        let table = table();
        let mut world = world();
        for z in -64..=64 {
            for x in [3, 4] {
                world.set(x, -1, z, 0);
            }
        }
        let start = feet(0, 0, 0);
        let target = feet(6, 0, 0);
        let solution = search_jump(
            &world,
            &table,
            start,
            [0.0; 3],
            true,
            target,
            JumpSearchConfig::default(),
        )
        .expect("a two-block gap is jumpable with a run-up");
        replay(&world, &table, start, &solution);
        println!(
            "two-block gap: {} input ticks, landed at {:?}",
            solution.ticks.len(),
            solution.landing
        );
    }

    #[test]
    fn refuses_a_gap_that_no_input_can_cross() {
        // Ten blocks of air: no vanilla jump reaches this. The answer must be a
        // budget failure, explicitly *not* a proof of impossibility.
        let table = table();
        let mut world = world();
        for z in -64..=64 {
            for x in 2..=12 {
                world.set(x, -1, z, 0);
            }
        }
        let start = feet(0, 0, 0);
        let target = feet(13, 0, 0);
        let result = search_jump(
            &world,
            &table,
            start,
            [0.0; 3],
            true,
            target,
            JumpSearchConfig::default(),
        );
        assert!(
            matches!(
                result,
                Err(JumpFailure::Budget) | Err(JumpFailure::NeverLeftGround)
            ),
            "a ten-block gap must not produce a solution, got {result:?}"
        );
    }

    #[test]
    fn a_blocked_start_is_reported_not_guessed() {
        let table = table();
        let mut world = world();
        world.set(0, 0, 0, STONE);
        let result = search_jump(
            &world,
            &table,
            feet(0, 0, 0),
            [0.0; 3],
            true,
            feet(4, 0, 0),
            JumpSearchConfig::default(),
        );
        assert_eq!(result, Err(JumpFailure::StartBlocked));
    }

    #[test]
    fn a_budget_failure_does_not_poison_a_larger_cached_search() {
        let table = table();
        let mut world = world();
        for z in -64..=64 {
            world.set(2, -1, z, 0);
        }
        let start = feet(0, 0, 0);
        let target = feet(4, 0, 0);
        let mut cache = JumpCache::new();
        let tiny = JumpSearchConfig {
            max_ticks: 1,
            beam: 1,
            yaw_samples: 1,
            yaw_span: 0.0,
            attempts: 1,
        };
        assert!(
            cache
                .get_or_search(&world, &table, start, target, tiny)
                .is_none()
        );
        assert_eq!(cache.len(), 1, "the tiny-budget result is cached by config");

        let solution = cache
            .get_or_search(&world, &table, start, target, JumpSearchConfig::default())
            .expect("the larger search must still be allowed to find the jump");
        replay(&world, &table, start, solution);
        assert_eq!(
            cache.len(),
            2,
            "different search budgets use distinct entries"
        );
    }

    #[test]
    fn the_cache_returns_the_same_verified_solution() {
        let table = table();
        let mut world = world();
        for z in -64..=64 {
            world.set(2, -1, z, 0);
        }
        let start = feet(0, 0, 0);
        let target = feet(4, 0, 0);
        let mut cache = JumpCache::new();
        let first = cache
            .get_or_search(&world, &table, start, target, JumpSearchConfig::default())
            .cloned()
            .expect("jump is findable");
        let second = cache
            .get_or_search(&world, &table, start, target, JumpSearchConfig::default())
            .cloned()
            .expect("cached jump is still there");
        assert_eq!(first, second);
        assert_eq!(cache.len(), 1);
    }
}
