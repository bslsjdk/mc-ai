//! Vanilla 1.21.1 player movement, in vanilla units.
//!
//! This is a port of the Python reference in `mcagent/player/physics.py`, which
//! was validated against a live 1.21.1 server (see the numbers in its module
//! docstring). The point of having it in Rust is that the *planner* has to agree
//! with the *executor*: an A* that believes it can jump three blocks is worse
//! than no A* at all, so the edge costs in [`crate::astar`] are produced by
//! actually simulating the move with these functions.
//!
//! Constants, in blocks per tick at 20 tps:
//!
//! * box 0.6 x 1.8, centred on x/z, feet at `y`;
//! * gravity 0.08, then `vy *= 0.98`;
//! * horizontal drag 0.98 airborne, 0.6 * 0.91 = 0.546 on the ground;
//! * ground acceleration 0.1 * speed ratio, air 0.02, sprint x1.3, sneak x0.3;
//! * jump sets `vy = 0.42`, apex 1.23 blocks;
//! * collisions resolve **Y, then X, then Z**. There is no step-up assist:
//!   every solid state collides as a full cube, so a 0.6 step clears
//!   nothing and higher ground needs a jump.
//!
//! Terminal speeds fall out of `accel / (1 - drag)`: walk 0.22, sprint 0.286.
//!
//! Two deliberate differences from the Python reference, both documented where
//! they apply: airborne horizontal speed is capped (see [`AIR_SPEED_LIMIT`]), and
//! swimming holds the jump input for as long as the player is in liquid instead
//! of for a single tick, because one tick of `+0.06` cannot lift a sinking box.

use crate::blocks::BlockTable;
use crate::world::BlockView;

pub const PLAYER_WIDTH: f64 = 0.6;
pub const PLAYER_HEIGHT: f64 = 1.8;
pub const EYE_HEIGHT: f64 = 1.62;
/// `generic.movement_speed` base, read from a live server.
pub const PLAYER_SPEED: f64 = 0.1;
pub const GRAVITY: f64 = 0.08;
pub const DRAG_AIR_XZ: f64 = 0.98;
pub const DRAG_GROUND_XZ: f64 = 0.6 * 0.91;
pub const DRAG_Y: f64 = 0.98;
pub const ACCEL_GROUND: f64 = 0.1;
pub const ACCEL_AIR: f64 = 0.02;
pub const SPRINT_FACTOR: f64 = 1.3;
pub const SNEAK_FACTOR: f64 = 0.3;
pub const JUMP_VELOCITY: f64 = 0.42;
/// Vanilla's `generic.step_height`: 0.6 blocks, which is exactly one slab or one
/// stair and *not* a full block.
///
/// This model collides every solid state as a full cube, so a 0.6 step can never
/// clear anything and there is no step-up assist. Higher ground is reached with a
/// jump edge, which is what a vanilla player does against a full block. The
/// constant is kept because it is the number an executor has to match, and
/// because the slab/stair case is the next thing to model properly.
pub const STEP_HEIGHT: f64 = 0.6;
pub const FLY_DRAG: f64 = 0.98;
pub const FLY_ACCELERATION: f64 = 0.1;
pub const SWIM_ACCELERATION: f64 = 0.02;
pub const SWIM_GRAVITY: f64 = 0.04;
pub const WATER_DRAG_XZ: f64 = 0.8;
pub const WATER_DRAG_Y: f64 = 0.8;
pub const EPSILON: f64 = 1.0e-7;

/// Upper bound on horizontal speed while airborne, in blocks per tick.
///
/// This is the ground terminal sprint speed, `0.13 / (1 - 0.546) = 0.286`, and
/// it exists as an explicit guard rather than as an accident of the constants. A
/// raw air acceleration of `0.02` combined with `0.98` drag converges to
/// `0.02 / 0.02 = 1.0` block/tick — 20 blocks per second — which no vanilla
/// client does. The Python reference was validated on the ground (walk 0.22,
/// sprint 0.286 against a live server); its airborne branch was never measured
/// the same way, so this crate refuses to *overestimate* air travel. A planner
/// that believes a jump clears more than it does routes the bot off cliffs, and
/// the whole point of simulating edges is to not do that.
pub const AIR_SPEED_LIMIT: f64 = 0.286;

/// Axis-aligned box in world blocks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min_x: f64,
    pub min_y: f64,
    pub min_z: f64,
    pub max_x: f64,
    pub max_y: f64,
    pub max_z: f64,
}

impl Aabb {
    pub fn at(x: f64, y: f64, z: f64, width: f64, height: f64) -> Self {
        let half = width / 2.0;
        Self {
            min_x: x - half,
            min_y: y,
            min_z: z - half,
            max_x: x + half,
            max_y: y + height,
            max_z: z + half,
        }
    }

    pub fn inflated(self, x: f64, y: f64, z: f64) -> Self {
        Self {
            min_x: self.min_x - x,
            min_y: self.min_y - y,
            min_z: self.min_z - z,
            max_x: self.max_x + x,
            max_y: self.max_y + y,
            max_z: self.max_z + z,
        }
    }

    pub fn intersects(&self, other: &Aabb) -> bool {
        self.min_x < other.max_x
            && self.max_x > other.min_x
            && self.min_y < other.max_y
            && self.max_y > other.min_y
            && self.min_z < other.max_z
            && self.max_z > other.min_z
    }

    #[inline]
    fn axis(&self, index: usize) -> (f64, f64) {
        match index {
            0 => (self.min_x, self.max_x),
            1 => (self.min_y, self.max_y),
            _ => (self.min_z, self.max_z),
        }
    }

    #[inline]
    fn span(&self, index: usize, low: bool) -> f64 {
        let (min, max) = self.axis(index);
        if low { min } else { max }
    }
}

/// Direction input to a `(dx, dz)` unit-ish vector.
///
/// Minecraft yaw is 0 = south (+Z) and grows toward west, so facing is
/// `(-sin, cos)` and the positive strafe direction is `(-cos, -sin)`.
pub fn input_vector(yaw: f64, forward: f64, strafe: f64) -> (f64, f64) {
    let rad = yaw.to_radians();
    let (sin, cos) = (rad.sin(), rad.cos());
    (
        forward * -sin + strafe * -cos,
        forward * cos + strafe * -sin,
    )
}

/// One tick's worth of integration, shared by [`Physics::tick`] and the step-up
/// settle so both use the same friction-then-acceleration ordering.
///
/// `grounded` decides the friction and acceleration constants; the caller has
/// already decided whether the player is in liquid.
fn integrate(
    velocity: [f64; 3],
    ax: f64,
    az: f64,
    grounded: bool,
    input: &TickInput,
) -> [f64; 3] {
    let friction = if grounded {
        DRAG_GROUND_XZ
    } else {
        DRAG_AIR_XZ
    };
    let mut vx = velocity[0] * friction;
    let mut vz = velocity[2] * friction;
    let mut vy = (velocity[1] - GRAVITY) * DRAG_Y;

    let accel = if grounded {
        ACCEL_GROUND
            * if input.sprint { SPRINT_FACTOR } else { 1.0 }
            * if input.sneak { SNEAK_FACTOR } else { 1.0 }
    } else {
        ACCEL_AIR
    };
    vx += ax * accel;
    vz += az * accel;

    if !grounded {
        let horizontal = (vx * vx + vz * vz).sqrt();
        if horizontal > AIR_SPEED_LIMIT {
            let scale = AIR_SPEED_LIMIT / horizontal;
            vx *= scale;
            vz *= scale;
        }
    }
    if grounded && input.jump {
        vy = JUMP_VELOCITY;
    }
    [vx, vy, vz]
}

/// Result of one simulated tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tick {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub on_ground: bool,
    /// Set when the tick ended in water or lava, for the planner's cost model.
    pub in_liquid: bool,
}

/// Inputs for one tick. Defaults describe "stand still".
#[derive(Debug, Clone, Copy, Default)]
pub struct TickInput {
    pub forward: f64,
    pub strafe: f64,
    pub yaw: f64,
    pub jump: bool,
    pub sneak: bool,
    pub sprint: bool,
    pub flying: bool,
}

/// Steps a player-shaped box through a world.
///
/// Collision candidates are collected into reusable buffers rather than fresh
/// `Vec`s. A single A* expansion simulates up to 24 candidate moves of up to 40
/// ticks each, and allocating a box list per tick made a 9000-node search take
/// minutes; the buffers bring that back to seconds without changing behaviour.
pub struct Physics<'a, V: BlockView + ?Sized> {
    world: &'a V,
    table: &'a BlockTable,
    width: f64,
    height: f64,
    step_height: f64,
    buffer_vertical: Vec<Aabb>,
    buffer_horizontal: Vec<Aabb>,
}

impl<'a, V: BlockView + ?Sized> Physics<'a, V> {
    pub fn new(world: &'a V, table: &'a BlockTable) -> Self {
        Self {
            world,
            table,
            width: PLAYER_WIDTH,
            height: PLAYER_HEIGHT,
            step_height: STEP_HEIGHT,
            buffer_vertical: Vec::with_capacity(32),
            buffer_horizontal: Vec::with_capacity(32),
        }
    }

    pub fn with_size(mut self, width: f64, height: f64, step_height: f64) -> Self {
        self.width = width;
        self.height = height;
        self.step_height = step_height;
        self
    }

    pub fn box_at(&self, position: [f64; 3]) -> Aabb {
        Aabb::at(
            position[0],
            position[1],
            position[2],
            self.width,
            self.height,
        )
    }

    /// Collect full-block boxes for every solid cell overlapping `area`.
    ///
    /// The area is clipped to the movement envelope vanilla needs: the box plus
    /// one block of slack in each direction, never more. Growing the query with
    /// `|velocity| + 1` instead — as the Python reference does — scans up to 4x4x4
    /// cells per axis for a fast fall, and an A* expansion simulates dozens of
    /// moves, so the cost multiplies into minutes.
    fn collect(&self, area: Aabb, out: &mut Vec<Aabb>) {
        out.clear();
        let x0 = area.min_x.floor() as i32;
        let x1 = area.max_x.ceil() as i32;
        let y0 = area.min_y.floor() as i32;
        let y1 = area.max_y.ceil() as i32;
        let z0 = area.min_z.floor() as i32;
        let z1 = area.max_z.ceil() as i32;
        for x in x0..x1 {
            for z in z0..z1 {
                for y in y0..y1 {
                    let solid = match self.world.block_state(x, y, z) {
                        // Unloaded geometry blocks, exactly like a wall.
                        None => true,
                        Some(state) => self.table.is_solid(state),
                    };
                    if solid {
                        out.push(Aabb {
                            min_x: f64::from(x),
                            min_y: f64::from(y),
                            min_z: f64::from(z),
                            max_x: f64::from(x + 1),
                            max_y: f64::from(y + 1),
                            max_z: f64::from(z + 1),
                        });
                    }
                }
            }
        }
    }

    /// True when the box at `position` overlaps no solid geometry.
    ///
    /// This is a direct cell test rather than a box test: every collider in the
    /// model is a full cube, so "the body cells are all non-solid" is equivalent
    /// and costs four to eight lookups instead of an allocation.
    pub fn free(&self, position: [f64; 3]) -> bool {
        let area = self.box_at(position);
        let x0 = area.min_x.floor() as i32;
        let x1 = (area.max_x - EPSILON).floor() as i32;
        let z0 = area.min_z.floor() as i32;
        let z1 = (area.max_z - EPSILON).floor() as i32;
        let y0 = area.min_y.floor() as i32;
        let y1 = (area.max_y - EPSILON).floor() as i32;
        for x in x0..=x1 {
            for z in z0..=z1 {
                for y in y0..=y1 {
                    let solid = match self.world.block_state(x, y, z) {
                        None => true,
                        Some(state) => self.table.is_solid(state),
                    };
                    if solid {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// True when solid geometry holds the feet up.
    ///
    /// Vanilla tests colliders whose top sits within 0.031 of the box bottom, so
    /// for full cubes this is "the cell just under the feet is solid". A 0.6-wide
    /// box can straddle two columns, so both are checked.
    ///
    /// Unloaded terrain reports **false**, the same way [`Self::free`] reports it
    /// as blocked: an unknown cell must not be assumed solid, because that would
    /// let a planner treat the edge of loaded chunks as a floor and walk into the
    /// void. Callers that need "is this safe to stand on" use
    /// [`crate::astar::Navigator::is_standable`], which requires *both* free body
    /// space and real support.
    pub fn supported(&self, position: [f64; 3]) -> bool {
        let probe_y = position[1] - 0.03;
        let cell_y = probe_y.floor() as i32;
        let x0 = (position[0] - self.width / 2.0).floor() as i32;
        let x1 = (position[0] + self.width / 2.0 - EPSILON).floor() as i32;
        let z0 = (position[2] - self.width / 2.0).floor() as i32;
        let z1 = (position[2] + self.width / 2.0 - EPSILON).floor() as i32;
        for x in x0..=x1 {
            for z in z0..=z1 {
                match self.world.block_state(x, cell_y, z) {
                    Some(state) if self.table.is_solid(state) => return true,
                    _ => {}
                }
            }
        }
        false
    }

    /// True when any of the cells the player's body occupies is liquid.
    pub fn in_liquid(&self, position: [f64; 3]) -> bool {
        let feet = position[1].floor() as i32;
        let head = (position[1] + self.height - 0.05).floor() as i32;
        let x = position[0].floor() as i32;
        let z = position[2].floor() as i32;
        (feet..=head).any(|y| match self.world.block_state(x, y, z) {
            Some(state) => self.table.info(state).is_liquid(),
            None => false,
        })
    }

    /// Shorten `distance` along `index` to the first solid surface.
    ///
    /// Only boxes wholly beyond the moving face count — vanilla's rule, and what
    /// keeps a player momentarily inside geometry from being flung sideways.
    fn clip(&self, area: Aabb, index: usize, distance: f64, boxes: &[Aabb]) -> f64 {
        if distance == 0.0 {
            return 0.0;
        }
        let mut distance = distance;
        let others: Vec<usize> = (0..3).filter(|axis| *axis != index).collect();
        let area_first = area.axis(others[0]);
        let area_second = area.axis(others[1]);
        for other in boxes {
            let first = other.axis(others[0]);
            let second = other.axis(others[1]);
            if !(first.0 < area_first.1 && first.1 > area_first.0) {
                continue;
            }
            if !(second.0 < area_second.1 && second.1 > area_second.0) {
                continue;
            }
            if distance < 0.0 {
                let limit = other.span(index, false) - area.span(index, true);
                if limit <= 0.0 && limit > distance {
                    distance = limit;
                }
            } else {
                let limit = other.span(index, true) - area.span(index, false);
                if limit >= 0.0 && limit < distance {
                    distance = limit;
                }
            }
        }
        distance
    }

    fn move_axis(
        &self,
        position: [f64; 3],
        velocity: [f64; 3],
        index: usize,
        boxes: &[Aabb],
    ) -> ([f64; 3], f64) {
        let clipped = self.clip(self.box_at(position), index, velocity[index], boxes);
        let mut moved = position;
        moved[index] += clipped;
        (moved, clipped)
    }

    /// Resolve a displacement along Y, then X, then Z, with step-up assist.
    fn move_box(&mut self, position: [f64; 3], velocity: [f64; 3]) -> ([f64; 3], [f64; 3], bool) {
        let [vx, vy, vz] = velocity;

        // Query window: the swept box, exactly as vanilla computes it. The `+ 1`
        // is not slack, it is part of the sweep: a box moving 0.2 into a wall still
        // needs the collider that is one block ahead, and a box falling fast needs
        // the floor it will reach. Clamping this to a smaller window made falls
        // pass through the ground and turned walking into a crawl, because the
        // ground clip never happened and `landed` stayed false.
        let sweep_x = vx.abs() + 1.0;
        let sweep_y = vy.abs() + 1.0;
        let sweep_z = vz.abs() + 1.0;

        let area = self.box_at(position).inflated(sweep_x, sweep_y, sweep_z);
        let mut boxes = std::mem::take(&mut self.buffer_vertical);
        self.collect(area, &mut boxes);
        let (position, clipped_y) = self.move_axis(position, velocity, 1, &boxes);
        self.buffer_vertical = boxes;
        let landed = vy < 0.0 && (clipped_y - vy).abs() > EPSILON;

        let area = self.box_at(position).inflated(sweep_x, 0.0, sweep_z);
        let mut boxes = std::mem::take(&mut self.buffer_horizontal);
        self.collect(area, &mut boxes);
        let (moved, dx) = self.move_axis(position, [vx, 0.0, vz], 0, &boxes);
        let (moved, dz) = self.move_axis(moved, [0.0, 0.0, vz], 2, &boxes);
        self.buffer_horizontal = boxes;

        // No step-up assist: see the note on STEP_HEIGHT. A blocked horizontal
        // move stays blocked, and the planner reaches higher ground with a jump
        // edge, which is what a player does.
        (moved, [dx, clipped_y, dz], landed)
    }

    /// Advance one tick.
    ///
    /// `input.jump` means "the jump key is held": on the ground it starts a jump,
    /// in liquid it swims upward for as long as it is held, which is what a
    /// player actually does to get out of water.
    pub fn tick(&mut self, position: [f64; 3], velocity: [f64; 3], input: TickInput) -> Tick {
        let [vx0, vy0, vz0] = velocity;
        let (ax, az) = input_vector(input.yaw, input.forward, input.strafe);
        let in_water = self.in_liquid(position);

        let mut vx = vx0;
        let mut vy = vy0;
        let mut vz = vz0;

        if input.flying {
            vx = (vx + ax * FLY_ACCELERATION) * FLY_DRAG;
            vz = (vz + az * FLY_ACCELERATION) * FLY_DRAG;
            vy = 0.0;
            let (moved, resolved, _) = self.move_box(position, [vx, vy, vz]);
            return Tick {
                position: moved,
                velocity: resolved,
                on_ground: self.supported(moved),
                in_liquid: false,
            };
        }

        if in_water {
            vx += ax * SWIM_ACCELERATION;
            vz += az * SWIM_ACCELERATION;
            vy = vy - SWIM_GRAVITY + if input.jump { 0.06 } else { 0.0 };
            // Water drag is applied after the move, as in the reference.
            let (moved, resolved, landed) = self.move_box(position, [vx, vy, vz]);
            return Tick {
                position: moved,
                velocity: [
                    resolved[0] * WATER_DRAG_XZ,
                    resolved[1] * WATER_DRAG_Y,
                    resolved[2] * WATER_DRAG_XZ,
                ],
                on_ground: landed || self.supported(moved),
                in_liquid: true,
            };
        }

        // Friction first, then acceleration. This ordering is what makes the
        // model reproduce the ground speeds that were measured on a live server:
        //
        //     v(n+1) = v(n) * f + a  =>  terminal = a / (1 - f)
        //     walking:  0.1  / 0.454 = 0.22 blocks/tick
        //     sprinting: 0.13 / 0.454 = 0.286 blocks/tick
        //
        // Adding the acceleration before the friction instead gives
        // `a * f / (1 - f) = 0.12`, which is exactly one extra friction factor
        // short of vanilla and would make every planned route twice as slow as
        // reality. Gravity keeps vanilla's own order, `(v - 0.08) * 0.98`, which
        // converges to the measured -3.92 blocks/tick terminal fall.
        let grounded = self.supported(position);
        let velocity = integrate([vx, vy, vz], ax, az, grounded, &input);
        let [vx, vy, vz] = velocity;

        let (moved, resolved, landed) = self.move_box(position, [vx, vy, vz]);
        // `landed` is vanilla's own vertical-collision test. The second clause
        // covers standing still: gravity is clipped away every tick, so the box
        // never "lands" but is still on the ground. A jump is *not* on the
        // ground, which is why the check requires non-upward velocity.
        let on_ground = landed || (resolved[1] <= 0.0 && self.supported(moved));
        Tick {
            position: moved,
            velocity: resolved,
            on_ground,
            in_liquid: false,
        }
    }

    /// Drop the box onto the floor; used after a teleport or a spawn.
    pub fn settle(&mut self, position: [f64; 3], ticks: usize) -> ([f64; 3], bool) {
        let mut position = position;
        let mut velocity = [0.0, 0.0, 0.0];
        let mut on_ground = false;
        for _ in 0..ticks {
            let tick = self.tick(position, velocity, TickInput::default());
            position = tick.position;
            velocity = tick.velocity;
            on_ground = tick.on_ground;
            if on_ground {
                break;
            }
        }
        (position, on_ground)
    }
}
